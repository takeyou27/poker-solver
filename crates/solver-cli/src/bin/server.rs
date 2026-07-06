//! ローカル API サーバ（std のみ、外部依存なし）。
//!
//! 起動時にエクイティ行列を構築しプリフロを1回解いてキャッシュ。接続ごとにスレッドで処理する
//! ので、フロップ解（長時間）の最中でも進捗ポーリングを並行して返せる。
//! メモリ保護のためフロップ解は `solve_lock` で**同時に1件のみ**。
//! 開発時は Vite(:5173) が `/api` をここ(:7878)へプロキシ。本番は `web/dist` を静的配信。
//!
//! エンドポイント:
//! - `GET /api/preflop/hu`                  → 100bb HU プリフロ（169クラス）
//! - `GET /api/flop?board=Js,Th,9c[&iters=] → SB open→BB call のフロップ解（BB 先手のルート戦略）
//! - `GET /api/flop/progress?board=Js,Th,9c → 進捗 {current,total,running}

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use solver_core::card::Card;
use solver_core::{
    BetConfig, FlopBlueprint, FlopSpot, HuPreflop, HuPreflopSolution, NavStep, NodeView, SolvedFlop,
    SixMaxPreflop, SixMaxSolution, SEAT_NAMES,
};

const ADDR: &str = "127.0.0.1:7878";
const SAMPLES: usize = 2000;
const ITERS: usize = 3000;
/// フロップ解の既定反復数（実測で決定：64で確信反転~1%・主に境界コンボ。`?iters=` で上書き可）。
const FLOP_ITERS: usize = 64;
/// オンデマンド解の強度バケット数（mean-field 近似・厳密比 ~110倍。`?buckets=` で上書き可）。
/// 実測で k=12 で頻度誤差が収束・確信反転はkに不変。安全マージンで16。
const FLOP_BUCKETS: usize = 16;
const SCENARIOS: [&str; 3] = ["srp", "3bet", "4bet"];

/// サーバ共有状態。
struct State {
    pre: HuPreflopSolution,
    /// 6max プリフロ解（HU 限定抽象化）。`spots` が各 (opener,defender,level) 局面。
    six: SixMaxSolution,
    /// 局面("srp"|"3bet"|"4bet") → 事前計算済みフロップ戦略（あれば即応答）。
    blueprints: HashMap<String, FlopBlueprint>,
    /// board文字列 → (現在の反復, 総反復)。解いている間だけ存在。
    progress: Mutex<HashMap<String, (Arc<AtomicUsize>, usize)>>,
    /// 同時に解くのは1件まで（メモリ保護）。
    solve_lock: Mutex<()>,
    /// "scenario|board" → 解いた木（フロップ1回解→ターン/リバーはツリー走査で即応答）。
    /// メモリ保護のため上限を超えたら一掃する（単純キャップ）。
    trees: Mutex<HashMap<String, Arc<(FlopSpot, SolvedFlop)>>>,
}

fn main() {
    eprintln!("[server] building equity + solving preflop (~20s)...");
    let hu = HuPreflop::new(SAMPLES, 1.0);
    let pre = hu.solve(ITERS);
    eprintln!("[server] HU preflop solved (expl={:.5})", pre.exploitability);
    eprintln!("[server] solving 6max preflop (HU-limited abstraction)...");
    let six = SixMaxPreflop::new(1200, 1.0).solve(2000);
    eprintln!("[server] 6max preflop solved: {} HU spots", six.spots.len());

    // 局面別の事前計算ブループリント（あれば）をロード。
    let mut blueprints = HashMap::new();
    for scn in SCENARIOS {
        let path = format!("flop_{scn}.bin");
        if let Ok(f) = std::fs::File::open(&path) {
            if let Ok(bp) = FlopBlueprint::read(&mut BufReader::new(f)) {
                eprintln!("[server] loaded {path}: {} flops", bp.len());
                blueprints.insert(scn.to_string(), bp);
            }
        }
    }
    if blueprints.is_empty() {
        eprintln!("[server] no blueprints; on-demand solve のみ（precompute で生成可）");
    }

    let state = Arc::new(State {
        pre,
        six,
        blueprints,
        progress: Mutex::new(HashMap::new()),
        solve_lock: Mutex::new(()),
        trees: Mutex::new(HashMap::new()),
    });

    let listener = TcpListener::bind(ADDR).unwrap_or_else(|e| {
        eprintln!("[server] bind {ADDR} failed: {e}");
        std::process::exit(1);
    });
    eprintln!("[server] listening on http://{ADDR}  (dev: run `npm run dev` in web/)");

    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let state = Arc::clone(&state);
                thread::spawn(move || handle(&s, &state));
            }
            Err(e) => eprintln!("[server] connection error: {e}"),
        }
    }
}

fn handle(stream: &TcpStream, state: &State) {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut header = String::new();
    while reader.read_line(&mut header).map(|n| n > 0).unwrap_or(false) {
        if header == "\r\n" || header == "\n" {
            break;
        }
        header.clear();
    }

    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
    let (status, ctype, body) = route(path, state);

    let mut w = stream;
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = w.write_all(head.as_bytes());
    let _ = w.write_all(&body);
    let _ = w.flush();
}

fn route(path: &str, state: &State) -> (&'static str, &'static str, Vec<u8>) {
    let (route, query) = match path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (path, ""),
    };
    match route {
        "/api/preflop/hu" => ("200 OK", "application/json", hu_json(&state.pre).into_bytes()),
        "/api/flop/progress" => (
            "200 OK",
            "application/json",
            progress_json(state, query).into_bytes(),
        ),
        "/api/flop" => match flop_json(state, query) {
            Ok(body) => ("200 OK", "application/json", body.into_bytes()),
            Err(msg) => ("400 Bad Request", "application/json", msg.into_bytes()),
        },
        "/api/node" => match node_json(state, query) {
            Ok(body) => ("200 OK", "application/json", body.into_bytes()),
            Err(msg) => ("400 Bad Request", "application/json", msg.into_bytes()),
        },
        "/api/spots" => ("200 OK", "application/json", spots_json(state).into_bytes()),
        "/api/preflop6/node" => match pf6_node_json(state, query) {
            Ok(body) => ("200 OK", "application/json", body.into_bytes()),
            Err(msg) => ("400 Bad Request", "application/json", msg.into_bytes()),
        },
        _ => serve_static(route),
    }
}

fn query_get<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then_some(v)
    })
}

fn hu_json(sol: &HuPreflopSolution) -> String {
    let mut hands = String::from("[");
    for (i, h) in sol.hands.iter().enumerate() {
        if i > 0 {
            hands.push(',');
        }
        hands.push_str(&format!(
            "{{\"hand\":\"{h}\",\"open\":{:.4},\"limp\":{:.4},\"call\":{:.4},\"threeBet\":{:.4}}}",
            sol.sb_open[i], sol.sb_limp[i], sol.bb_call[i], sol.bb_3bet[i]
        ));
    }
    hands.push(']');
    format!(
        "{{\"openFreq\":{:.4},\"gameValue\":{:.4},\"exploitability\":{:.5},\"hands\":{hands}}}",
        sol.open_frequency(),
        sol.game_value,
        sol.exploitability,
    )
}

/// 進捗を返す（解いていなければ running=false）。
fn progress_json(state: &State, query: &str) -> String {
    let board = query_get(query, "board").unwrap_or("");
    let map = state.progress.lock().unwrap();
    if let Some((cur, total)) = map.get(board) {
        format!(
            "{{\"current\":{},\"total\":{},\"running\":true}}",
            cur.load(Ordering::Relaxed),
            total
        )
    } else {
        "{\"current\":0,\"total\":0,\"running\":false}".to_string()
    }
}

/// `board=Js,Th,9c&scenario=srp|3bet|4bet` のフロップ戦略を返す。ブループリントにあれば即応答、
/// 無ければ局面のレンジを伝播してオンデマンドで解く（進捗は `progress` へ）。
fn flop_json(state: &State, query: &str) -> Result<String, String> {
    let board_str = query_get(query, "board").ok_or(r#"{"error":"board required"}"#)?;
    let scenario = query_get(query, "scenario").unwrap_or("srp");
    let cards: Vec<Card> = board_str
        .split(',')
        .filter_map(|s| Card::from_str(s).ok())
        .collect();
    if cards.len() != 3 {
        return Err(r#"{"error":"board must be 3 cards (e.g. Js,Th,9c)"}"#.to_string());
    }
    let board = [cards[0], cards[1], cards[2]];

    // 1) 事前計算ブループリント（即応答）。
    if let Some(bp) = state.blueprints.get(scenario) {
        if let Some(strategy) = bp.lookup(board) {
            let combos = FlopSpot::enumerate_combos(board);
            let strat_f64: Vec<Vec<f64>> = strategy
                .iter()
                .map(|row| row.iter().map(|&x| f64::from(x)).collect())
                .collect();
            return Ok(build_flop_json(board, &bp.actions, &combos, &strat_f64));
        }
    }

    // 2) オンデマンド解（局面の pot/stack/レンジを使う）。
    let (pot, stack, oop, ip) = state
        .pre
        .postflop_scenario(scenario)
        .ok_or(r#"{"error":"scenario must be srp|3bet|4bet"}"#)?;
    let iters = query_get(query, "iters")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(FLOP_ITERS)
        .clamp(10, 1000);
    let buckets = query_get(query, "buckets")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(FLOP_BUCKETS)
        .clamp(4, 1326);

    // 同時に解くのは1件まで（メモリ保護）。
    let _guard = state.solve_lock.lock().unwrap();

    let r_oop = FlopSpot::combo_range_from_classes(board, &oop);
    let r_ip = FlopSpot::combo_range_from_classes(board, &ip);
    // フロップは Check/Bet50%/Bet100%、ターン/リバーは1サイズ(75%)。レイズはポット大1サイズ。
    // フロップ Check/Bet50%/Bet100%＋レイズ、ターン/リバー bet 75%＋レイズ（ポット大1サイズ）。
    let cfg_flop = BetConfig {
        bet_fractions: vec![0.5, 1.0],
        raise_fractions: vec![1.0],
        commit_spr: 1.0,
        allow_allin: false,
    };
    let cfg_later = BetConfig {
        bet_fractions: vec![0.75],
        raise_fractions: vec![1.0],
        commit_spr: 1.0,
        allow_allin: false,
    };
    let spot = FlopSpot::new(board, pot, stack, r_oop, r_ip, cfg_flop, cfg_later);

    let counter = Arc::new(AtomicUsize::new(0));
    state
        .progress
        .lock()
        .unwrap()
        .insert(board_str.to_string(), (Arc::clone(&counter), iters));
    let strat = spot.solve_strategy_bucketed(iters, buckets, Some(&counter));
    state.progress.lock().unwrap().remove(board_str);

    Ok(build_flop_json(board, &strat.actions, &strat.combos, &strat.strategy))
}

/// フロップ応答 JSON を組み立てる（ブループリント／オンデマンド共通）。
fn build_flop_json(
    board: [Card; 3],
    actions: &[String],
    combos: &[(Card, Card)],
    strategy: &[Vec<f64>],
) -> String {
    let actions_s = actions
        .iter()
        .map(|a| format!("\"{a}\""))
        .collect::<Vec<_>>()
        .join(",");
    let mut combos_s = String::from("[");
    for (k, (a, b)) in combos.iter().enumerate() {
        if k > 0 {
            combos_s.push(',');
        }
        let s = strategy[k]
            .iter()
            .map(|v| format!("{v:.4}"))
            .collect::<Vec<_>>()
            .join(",");
        combos_s.push_str(&format!("{{\"c\":[\"{a}\",\"{b}\"],\"s\":[{s}]}}"));
    }
    combos_s.push(']');
    format!(
        "{{\"board\":[\"{}\",\"{}\",\"{}\"],\"actions\":[{actions_s}],\"combos\":{combos_s}}}",
        board[0], board[1], board[2],
    )
}

/// `board=Js,Th,9c&scenario=srp&line=a0,a0,2c,a1` のノード戦略を返す。フロップを1回解いて
/// 木をキャッシュし、ターン/リバーは木の走査で即応答（ストリート横断ナビ）。
fn node_json(state: &State, query: &str) -> Result<String, String> {
    let board_str = query_get(query, "board").ok_or(r#"{"error":"board required"}"#)?;
    let line_str = query_get(query, "line").unwrap_or("");
    let cards: Vec<Card> = board_str
        .split(',')
        .filter_map(|s| Card::from_str(s).ok())
        .collect();
    if cards.len() != 3 {
        return Err(r#"{"error":"board must be 3 cards (e.g. Js,Th,9c)"}"#.to_string());
    }
    let board = [cards[0], cards[1], cards[2]];
    let line = parse_line(line_str)?;

    // `spot=<id>`（6max 局面）優先。無ければ `scenario`（HU SB-vs-BB 互換）。
    let (cachekey, pot, stack, oop, ip) = if let Some(s) = query_get(query, "spot") {
        let id: usize = s.parse().map_err(|_| r#"{"error":"bad spot id"}"#.to_string())?;
        let sp = state.six.spots.get(id).ok_or(r#"{"error":"spot out of range"}"#)?;
        (format!("spot{id}|{board_str}"), sp.pot, sp.stack, sp.oop.clone(), sp.ip.clone())
    } else {
        let scenario = query_get(query, "scenario").unwrap_or("srp");
        let (pot, stack, oop, ip) = state
            .pre
            .postflop_scenario(scenario)
            .ok_or(r#"{"error":"scenario must be srp|3bet|4bet"}"#)?;
        (format!("{scenario}|{board_str}"), pot, stack, oop, ip)
    };

    let tree = get_or_solve_tree(state, &cachekey, board, board_str, pot, stack, &oop, &ip)?;
    let (spot, sf) = &*tree;
    let view = spot
        .navigate(sf, &line)
        .ok_or(r#"{"error":"invalid line"}"#)?;
    Ok(node_view_json(&view))
}

/// プリフロ・ノード戦略（ブレッドクラム連鎖用）。`line=0,0,0,1,0,1`（アクション index 列）。
fn pf6_node_json(state: &State, query: &str) -> Result<String, String> {
    let line_str = query_get(query, "line").unwrap_or("");
    let line: Vec<usize> = if line_str.is_empty() {
        Vec::new()
    } else {
        line_str
            .split(',')
            .map(|s| s.parse::<usize>().map_err(|_| r#"{"error":"bad line"}"#.to_string()))
            .collect::<Result<_, _>>()?
    };
    let v = state
        .six
        .navigate(&line)
        .ok_or(r#"{"error":"invalid line"}"#)?;

    let seat = v.seat.map_or("null".to_string(), |s| format!("\"{}\"", SEAT_NAMES[s]));
    let actions = v
        .actions
        .iter()
        .map(|a| format!("\"{a}\""))
        .collect::<Vec<_>>()
        .join(",");
    let spot_id = v.spot_id.map_or("null".to_string(), |i| i.to_string());

    let mut classes = String::from("[");
    if v.kind == "decision" {
        for (i, h) in state.six.hands.iter().enumerate() {
            if i > 0 {
                classes.push(',');
            }
            let s = v.strategy[i]
                .iter()
                .map(|x| format!("{x:.4}"))
                .collect::<Vec<_>>()
                .join(",");
            classes.push_str(&format!("{{\"h\":\"{h}\",\"w\":{:.4},\"s\":[{s}]}}", v.weight[i]));
        }
    }
    classes.push(']');

    Ok(format!(
        "{{\"kind\":\"{}\",\"seat\":{seat},\"stack\":{:.1},\"actions\":[{actions}],\"classes\":{classes},\"spotId\":{spot_id},\"note\":\"{}\"}}",
        v.kind, v.stack, v.note
    ))
}

/// 6max 局面一覧（UI のマッチアップ選択用）。
fn spots_json(state: &State) -> String {
    let mut out = String::from("[");
    for (id, sp) in state.six.spots.iter().enumerate() {
        if id > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":{id},\"opener\":\"{}\",\"defender\":\"{}\",\"oop\":\"{}\",\"ip\":\"{}\",\"level\":\"{}\",\"pot\":{:.1},\"stack\":{:.1}}}",
            // opener = 後アクション（IP寄り）ではなく「最初に攻めた席」を出したいが、簡潔に oop/ip を出す。
            SEAT_NAMES[sp.oop_seat], SEAT_NAMES[sp.ip_seat],
            SEAT_NAMES[sp.oop_seat], SEAT_NAMES[sp.ip_seat],
            sp.level, sp.pot, sp.stack
        ));
    }
    out.push(']');
    out
}

/// 解いた木を取得（無ければ解いてキャッシュ）。`cachekey` は "spotN|board" 等。
#[allow(clippy::too_many_arguments)]
fn get_or_solve_tree(
    state: &State,
    cachekey: &str,
    board: [Card; 3],
    board_str: &str,
    pot: f64,
    stack: f64,
    oop: &[f64],
    ip: &[f64],
) -> Result<Arc<(FlopSpot, SolvedFlop)>, String> {
    let key = cachekey.to_string();
    if let Some(t) = state.trees.lock().unwrap().get(&key) {
        return Ok(Arc::clone(t));
    }

    // 同時に解くのは1件まで（メモリ保護）。ロック後に再確認（他スレッドが解いたかも）。
    let _guard = state.solve_lock.lock().unwrap();
    if let Some(t) = state.trees.lock().unwrap().get(&key) {
        return Ok(Arc::clone(t));
    }

    let r_oop = FlopSpot::combo_range_from_classes(board, oop);
    let r_ip = FlopSpot::combo_range_from_classes(board, ip);
    let cfg_flop = BetConfig {
        bet_fractions: vec![0.5, 1.0],
        raise_fractions: vec![1.0],
        commit_spr: 1.0,
        allow_allin: false,
    };
    let cfg_later = BetConfig {
        bet_fractions: vec![0.75],
        raise_fractions: vec![1.0],
        commit_spr: 1.0,
        allow_allin: false,
    };
    let spot = FlopSpot::new(board, pot, stack, r_oop, r_ip, cfg_flop, cfg_later);

    let counter = Arc::new(AtomicUsize::new(0));
    state
        .progress
        .lock()
        .unwrap()
        .insert(board_str.to_string(), (Arc::clone(&counter), FLOP_ITERS));
    let sf = spot.solve_tree_bucketed(FLOP_ITERS, FLOP_BUCKETS, Some(&counter));
    state.progress.lock().unwrap().remove(board_str);

    let arc = Arc::new((spot, sf));
    let mut trees = state.trees.lock().unwrap();
    if trees.len() >= 12 {
        trees.clear(); // 単純キャップ（メモリ保護）。
    }
    trees.insert(key, Arc::clone(&arc));
    Ok(arc)
}

/// ライン文字列 `a0,a0,2c,a1` を [`NavStep`] 列へ。`a<n>`=アクション、それ以外=カード文字列。
fn parse_line(s: &str) -> Result<Vec<NavStep>, String> {
    if s.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for tok in s.split(',') {
        if let Some(rest) = tok.strip_prefix('a') {
            let i = rest
                .parse::<usize>()
                .map_err(|_| r#"{"error":"bad action token"}"#.to_string())?;
            out.push(NavStep::Action(i));
        } else {
            let card = Card::from_str(tok).map_err(|_| r#"{"error":"bad card token"}"#.to_string())?;
            out.push(NavStep::Card(card.index()));
        }
    }
    Ok(out)
}

/// [`NodeView`] を JSON 文字列へ。
fn node_view_json(v: &NodeView) -> String {
    let board = v
        .board
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(",");
    let actions = v
        .actions
        .iter()
        .map(|a| format!("\"{a}\""))
        .collect::<Vec<_>>()
        .join(",");
    let deal = v
        .deal_cards
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(",");
    let to_act = v.to_act.map_or("null".to_string(), |p| p.to_string());

    let has_strat = !v.strategy.is_empty();
    let mut combos = String::from("[");
    for (k, (a, b)) in v.combos.iter().enumerate() {
        if k > 0 {
            combos.push(',');
        }
        let s = if has_strat {
            v.strategy[k]
                .iter()
                .map(|x| format!("{x:.4}"))
                .collect::<Vec<_>>()
                .join(",")
        } else {
            String::new()
        };
        combos.push_str(&format!(
            "{{\"c\":[\"{a}\",\"{b}\"],\"s\":[{s}],\"w\":{:.5}}}",
            v.reach[k]
        ));
    }
    combos.push(']');

    format!(
        "{{\"street\":{},\"board\":[{board}],\"pot\":{:.1},\"stack\":{:.1},\"kind\":\"{}\",\"toAct\":{to_act},\"actions\":[{actions}],\"dealCards\":[{deal}],\"combos\":{combos}}}",
        v.street, v.pot, v.stack, v.kind,
    )
}

/// `web/dist` から静的ファイルを配信（本番用）。パストラバーサルは拒否。
fn serve_static(route: &str) -> (&'static str, &'static str, Vec<u8>) {
    if route.contains("..") {
        return ("403 Forbidden", "text/plain", b"forbidden".to_vec());
    }
    let rel = if route == "/" { "/index.html" } else { route };
    let full = format!("web/dist{rel}");
    match std::fs::read(&full) {
        Ok(bytes) => ("200 OK", content_type(&full), bytes),
        Err(_) => (
            "404 Not Found",
            "text/plain",
            b"not found (run `npm run build` in web/, or use `npm run dev`)".to_vec(),
        ),
    }
}

fn content_type(path: &str) -> &'static str {
    match Path::new(path).extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}
