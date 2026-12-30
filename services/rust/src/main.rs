use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::Utc;
use rusqlite::{params, params_from_iter, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tower_http::cors::{Any, CorsLayer};

#[derive(Clone)]
struct AppState {
    db: Arc<Mutex<Connection>>,
    data_dir: PathBuf,
    log_path: PathBuf,
    log_lock: Arc<Mutex<()>>,
    frontend_html: String,
    db_name: String,
}

#[derive(Serialize)]
struct Pizza {
    id: i64,
    name: String,
    name_normalized: String,
    category: String,
    size: String,
    price_cents: i64,
    ingredients: String,
    available: bool,
    created_at: String,
}

#[derive(Deserialize)]
struct PizzaInput {
    name: String,
    category: Option<String>,
    size: Option<String>,
    price_cents: i64,
    ingredients: Option<String>,
    available: Option<bool>,
}

#[derive(Deserialize)]
struct PizzaFilter {
    search: Option<String>,
    category: Option<String>,
}

#[derive(Deserialize)]
struct BenchQuery {
    category: Option<String>,
    region: Option<String>,
    min_amount: Option<i64>,
    limit: Option<usize>,
}

#[derive(Serialize, Clone)]
struct TxSample {
    id: i64,
    customer_code: String,
    category: String,
    region: String,
    amount_cents: i64,
    created_date: String,
}

#[derive(Serialize)]
struct BenchmarkResult {
    engine: &'static str,
    language: &'static str,
    file_bytes: u64,
    total_rows: i64,
    matched_rows: i64,
    sum_amount_cents: i64,
    avg_amount_cents: f64,
    elapsed_ms: f64,
    rss_mb: f64,
    sample: Vec<TxSample>,
}

#[derive(Serialize)]
struct LogEntry<'a> {
    timestamp: String,
    service: &'static str,
    method: &'a str,
    path: &'a str,
    status: u16,
    duration_ms: f64,
    rss_mb: f64,
    message: String,
}

fn normalize_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.trim().chars() {
        let mapped = match ch {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' | 'Å' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => Some('e'),
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => Some('i'),
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => Some('o'),
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => Some('u'),
            'ç' | 'Ç' => Some('c'),
            'ñ' | 'Ñ' => Some('n'),
            c if c.is_ascii() => Some(c.to_ascii_lowercase()),
            _ => None,
        };
        if let Some(c) = mapped {
            out.push(c);
        }
    }
    out
}

fn get_rss_mb() -> f64 {
    if let Ok(content) = fs::read_to_string("/proc/self/statm") {
        let mut parts = content.split_whitespace();
        let _ = parts.next();
        if let Some(res) = parts.next() {
            if let Ok(pages) = res.parse::<u64>() {
                return ((pages * 4096) as f64 / (1024.0 * 1024.0) * 100.0).round() / 100.0;
            }
        }
    }
    0.0
}

fn write_log(state: &AppState, method: &str, path: &str, status: u16, dur_ms: f64, msg: String) {
    let entry = LogEntry {
        timestamp: Utc::now().to_rfc3339(),
        service: "rust",
        method,
        path,
        status,
        duration_ms: (dur_ms * 1000.0).round() / 1000.0,
        rss_mb: get_rss_mb(),
        message: msg,
    };
    if let Ok(mut line) = serde_json::to_string(&entry) {
        line.push('\n');
        let _guard = state.log_lock.lock().unwrap();
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&state.log_path)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

fn json_with_timing<T: Serialize>(status: StatusCode, start: Instant, body: T) -> (Response, f64) {
    let dur_ms = start.elapsed().as_secs_f64() * 1000.0;
    let mut headers = HeaderMap::new();
    headers.insert("X-Language", HeaderValue::from_static("rust"));
    if let Ok(v) = HeaderValue::from_str(&format!("{:.3}", dur_ms)) {
        headers.insert("X-Response-Time-Ms", v);
    }
    headers.insert(
        "Access-Control-Expose-Headers",
        HeaderValue::from_static("X-Response-Time-Ms, X-Language"),
    );
    ((status, headers, Json(body)).into_response(), dur_ms)
}

fn init_sqlite(db_path: &PathBuf) -> Connection {
    if let Some(parent) = db_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let conn = Connection::open(db_path).expect("failed to open sqlite db");
    let _ = conn.busy_timeout(Duration::from_secs(5));
    let _ = conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE IF NOT EXISTS pizzas (
             id INTEGER PRIMARY KEY,
             name TEXT NOT NULL,
             name_normalized TEXT NOT NULL,
             category TEXT NOT NULL,
             size TEXT NOT NULL DEFAULT 'G',
             price_cents INTEGER NOT NULL,
             ingredients TEXT NOT NULL,
             available INTEGER NOT NULL DEFAULT 1,
             created_at TEXT NOT NULL DEFAULT ''
         );
         CREATE INDEX IF NOT EXISTS idx_pizzas_name_norm ON pizzas (name_normalized);
         CREATE INDEX IF NOT EXISTS idx_pizzas_category ON pizzas (category);",
    );

    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM pizzas", [], |r| r.get(0))
        .unwrap_or(0);
    if count == 0 {
        let now = Utc::now().to_rfc3339();
        let seeds = [
            ("Margherita Clássica", "Tradicional", "G", 4990i64, "Molho San Marzano, mussarela de búfala, manjericão fresco e azeite extravirgem"),
            ("Calabresa Artesanal", "Tradicional", "G", 5290, "Molho de tomate, calabresa defumada fatiada, cebola roxa e orégano"),
            ("Quatro Queijos Trufada", "Especial", "G", 6490, "Mussarela, gorgonzola, parmesão 24 meses, catupiry e azeite trufado"),
            ("Rúcula com Tomate Seco", "Vegana", "M", 5690, "Molho artesanal, queijo vegetal de castanha, tomate seco e rúcula selvagem"),
            ("Chocolate Belga com Morango", "Doce", "M", 5990, "Ganache de chocolate meio amargo belga, morangos frescos e raspas de chocolate"),
        ];
        for (name, cat, sz, price, ing) in seeds {
            let norm = normalize_ascii(name);
            let _ = conn.execute(
                "INSERT INTO pizzas (name, name_normalized, category, size, price_cents, ingredients, available, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7)",
                params![name, norm, cat, sz, price, ing, now],
            );
        }
    }
    conn
}

async fn frontend(State(state): State<AppState>) -> Html<String> {
    Html(state.frontend_html.clone())
}

async fn health(State(state): State<AppState>) -> Response {
    let start = Instant::now();
    let db = state.db.clone();
    let db_ok = tokio::task::spawn_blocking(move || {
        let conn = db.lock().unwrap();
        conn.query_row("SELECT 1", [], |r| r.get::<_, i64>(0)).is_ok()
    })
    .await
    .unwrap_or(false);

    let status = if db_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let (resp, _) = json_with_timing(
        status,
        start,
        serde_json::json!({
            "status": if db_ok { "ok" } else { "error" },
            "language": "rust",
            "version": "Rust 1.86",
            "database": state.db_name,
            "db_state": if db_ok { "connected (sqlite)" } else { "disconnected" },
            "rss_mb": get_rss_mb()
        }),
    );
    resp
}

async fn list_pizzas(
    State(state): State<AppState>,
    Query(filter): Query<PizzaFilter>,
) -> Response {
    let start = Instant::now();
    let search_norm = normalize_ascii(&filter.search.unwrap_or_default());
    let category = filter.category.unwrap_or_default().trim().to_string();
    let db = state.db.clone();

    let res = tokio::task::spawn_blocking(move || -> Result<Vec<Pizza>, String> {
        let conn = db.lock().unwrap();
        let mut sql = String::from(
            "SELECT id, name, name_normalized, category, size, price_cents, ingredients, available, created_at FROM pizzas WHERE 1=1",
        );
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        if !search_norm.is_empty() {
            sql.push_str(" AND name_normalized LIKE ?");
            vals.push(format!("%{}%", search_norm).into());
        }
        if !category.is_empty() {
            sql.push_str(" AND category = ?");
            vals.push(category.into());
        }
        sql.push_str(" ORDER BY id DESC");

        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(vals.iter()), |r| {
                let avail: i64 = r.get(7)?;
                Ok(Pizza {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    name_normalized: r.get(2)?,
                    category: r.get(3)?,
                    size: r.get(4)?,
                    price_cents: r.get(5)?,
                    ingredients: r.get(6)?,
                    available: avail != 0,
                    created_at: r.get(8)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut pizzas = Vec::new();
        for row in rows {
            if let Ok(p) = row {
                pizzas.push(p);
            }
        }
        Ok(pizzas)
    })
    .await;

    match res {
        Ok(Ok(pizzas)) => {
            let count = pizzas.len();
            let (resp, d) = json_with_timing(StatusCode::OK, start, pizzas);
            write_log(&state, "GET", "/api/pizzas", 200, d, format!("listed {} pizzas", count));
            resp
        }
        Ok(Err(e)) => {
            let (resp, d) = json_with_timing(StatusCode::INTERNAL_SERVER_ERROR, start, serde_json::json!({"error": e}));
            write_log(&state, "GET", "/api/pizzas", 500, d, e);
            resp
        }
        Err(e) => {
            let (resp, d) = json_with_timing(StatusCode::INTERNAL_SERVER_ERROR, start, serde_json::json!({"error": e.to_string()}));
            write_log(&state, "GET", "/api/pizzas", 500, d, e.to_string());
            resp
        }
    }
}

async fn create_pizza(State(state): State<AppState>, Json(input): Json<PizzaInput>) -> Response {
    let start = Instant::now();
    let name = input.name.trim().to_string();
    if name.is_empty() {
        let (resp, d) = json_with_timing(StatusCode::BAD_REQUEST, start, serde_json::json!({"error": "name required"}));
        write_log(&state, "POST", "/api/pizzas", 400, d, "name required".into());
        return resp;
    }

    let norm = normalize_ascii(&name);
    let category = input.category.unwrap_or_else(|| "Tradicional".into());
    let size = input.size.unwrap_or_else(|| "G".into());
    let ingredients = input.ingredients.unwrap_or_default();
    let available = input.available.unwrap_or(true);
    let price_cents = input.price_cents;
    let now = Utc::now().to_rfc3339();
    let db = state.db.clone();

    let res = tokio::task::spawn_blocking(move || -> Result<Pizza, String> {
        let conn = db.lock().unwrap();
        let avail_i64: i64 = if available { 1 } else { 0 };
        conn.execute(
            "INSERT INTO pizzas (name, name_normalized, category, size, price_cents, ingredients, available, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![name, norm, category, size, price_cents, ingredients, avail_i64, now],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        Ok(Pizza {
            id,
            name,
            name_normalized: norm,
            category,
            size,
            price_cents,
            ingredients,
            available,
            created_at: now,
        })
    })
    .await;

    match res {
        Ok(Ok(pizza)) => {
            let id = pizza.id;
            let (resp, d) = json_with_timing(StatusCode::CREATED, start, pizza);
            write_log(&state, "POST", "/api/pizzas", 201, d, format!("created pizza #{}", id));
            resp
        }
        Ok(Err(e)) => {
            let (resp, d) = json_with_timing(StatusCode::INTERNAL_SERVER_ERROR, start, serde_json::json!({"error": e}));
            write_log(&state, "POST", "/api/pizzas", 500, d, e);
            resp
        }
        Err(e) => {
            let (resp, d) = json_with_timing(StatusCode::INTERNAL_SERVER_ERROR, start, serde_json::json!({"error": e.to_string()}));
            write_log(&state, "POST", "/api/pizzas", 500, d, e.to_string());
            resp
        }
    }
}

async fn get_pizza(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    let start = Instant::now();
    let path = format!("/api/pizzas/{}", id);
    let db = state.db.clone();

    let res = tokio::task::spawn_blocking(move || -> Option<Pizza> {
        let conn = db.lock().unwrap();
        conn.query_row(
            "SELECT id, name, name_normalized, category, size, price_cents, ingredients, available, created_at FROM pizzas WHERE id = ?1",
            params![id],
            |r| {
                let avail: i64 = r.get(7)?;
                Ok(Pizza {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    name_normalized: r.get(2)?,
                    category: r.get(3)?,
                    size: r.get(4)?,
                    price_cents: r.get(5)?,
                    ingredients: r.get(6)?,
                    available: avail != 0,
                    created_at: r.get(8)?,
                })
            },
        )
        .ok()
    })
    .await;

    match res {
        Ok(Some(pizza)) => {
            let (resp, d) = json_with_timing(StatusCode::OK, start, pizza);
            write_log(&state, "GET", &path, 200, d, format!("fetched pizza #{}", id));
            resp
        }
        _ => {
            let (resp, d) = json_with_timing(StatusCode::NOT_FOUND, start, serde_json::json!({"error": "not found"}));
            write_log(&state, "GET", &path, 404, d, "not found".into());
            resp
        }
    }
}

async fn update_pizza(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<PizzaInput>,
) -> Response {
    let start = Instant::now();
    let path = format!("/api/pizzas/{}", id);
    let name = input.name.trim().to_string();
    let norm = normalize_ascii(&name);
    let category = input.category.unwrap_or_else(|| "Tradicional".into());
    let size = input.size.unwrap_or_else(|| "G".into());
    let ingredients = input.ingredients.unwrap_or_default();
    let available = input.available.unwrap_or(true);
    let price_cents = input.price_cents;
    let db = state.db.clone();

    let res = tokio::task::spawn_blocking(move || -> Option<Pizza> {
        let conn = db.lock().unwrap();
        let avail_i64: i64 = if available { 1 } else { 0 };
        let changed = conn
            .execute(
                "UPDATE pizzas SET name = ?1, name_normalized = ?2, category = ?3, size = ?4, price_cents = ?5, ingredients = ?6, available = ?7 WHERE id = ?8",
                params![name, norm, category, size, price_cents, ingredients, avail_i64, id],
            )
            .unwrap_or(0);
        if changed == 0 {
            return None;
        }
        conn.query_row(
            "SELECT id, name, name_normalized, category, size, price_cents, ingredients, available, created_at FROM pizzas WHERE id = ?1",
            params![id],
            |r| {
                let avail: i64 = r.get(7)?;
                Ok(Pizza {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    name_normalized: r.get(2)?,
                    category: r.get(3)?,
                    size: r.get(4)?,
                    price_cents: r.get(5)?,
                    ingredients: r.get(6)?,
                    available: avail != 0,
                    created_at: r.get(8)?,
                })
            },
        )
        .ok()
    })
    .await;

    match res {
        Ok(Some(pizza)) => {
            let (resp, d) = json_with_timing(StatusCode::OK, start, pizza);
            write_log(&state, "PUT", &path, 200, d, format!("updated pizza #{}", id));
            resp
        }
        _ => {
            let (resp, d) = json_with_timing(StatusCode::NOT_FOUND, start, serde_json::json!({"error": "not found"}));
            write_log(&state, "PUT", &path, 404, d, "not found".into());
            resp
        }
    }
}

async fn delete_pizza(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    let start = Instant::now();
    let path = format!("/api/pizzas/{}", id);
    let db = state.db.clone();

    let changed = tokio::task::spawn_blocking(move || {
        let conn = db.lock().unwrap();
        conn.execute("DELETE FROM pizzas WHERE id = ?1", params![id])
            .unwrap_or(0)
    })
    .await
    .unwrap_or(0);

    if changed > 0 {
        let (resp, d) = json_with_timing(StatusCode::OK, start, serde_json::json!({"deleted": true, "id": id}));
        write_log(&state, "DELETE", &path, 200, d, format!("deleted pizza #{}", id));
        resp
    } else {
        let (resp, d) = json_with_timing(StatusCode::NOT_FOUND, start, serde_json::json!({"error": "not found"}));
        write_log(&state, "DELETE", &path, 404, d, "not found".into());
        resp
    }
}

#[inline]
fn parse_fast_i64(bytes: &[u8]) -> i64 {
    let mut v: i64 = 0;
    for &b in bytes {
        if b.is_ascii_digit() {
            v = v * 10 + (b - b'0') as i64;
        }
    }
    v
}

async fn benchmark_csv(
    State(state): State<AppState>,
    Query(q): Query<BenchQuery>,
) -> Response {
    let start = Instant::now();
    let csv_path = state.data_dir.join("transactions.csv");
    let category = q.category.unwrap_or_default();
    let region = q.region.unwrap_or_default();
    let min_amount = q.min_amount.unwrap_or(0);
    let limit = q.limit.unwrap_or(10).clamp(1, 100);

    let result = tokio::task::spawn_blocking(move || -> Result<BenchmarkResult, String> {
        let meta = fs::metadata(&csv_path).map_err(|e| e.to_string())?;
        let t0 = Instant::now();
        let file = File::open(&csv_path).map_err(|e| e.to_string())?;
        let mut reader = BufReader::with_capacity(256 * 1024, file);
        let mut buf = Vec::with_capacity(256);

        let _ = reader.read_until(b'\n', &mut buf);

        let cat_bytes = category.as_bytes();
        let reg_bytes = region.as_bytes();
        let mut total_rows: i64 = 0;
        let mut matched_rows: i64 = 0;
        let mut sum_amount: i64 = 0;
        let mut top: Vec<TxSample> = Vec::with_capacity(limit + 1);
        let mut min_top: i64 = -1;

        loop {
            buf.clear();
            let n = reader.read_until(b'\n', &mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            let mut end = buf.len();
            while end > 0 && (buf[end - 1] == b'\n' || buf[end - 1] == b'\r') {
                end -= 1;
            }
            if end == 0 {
                continue;
            }
            let line = &buf[..end];
            total_rows += 1;

            let mut f_start = [0usize; 10];
            let mut f_end = [0usize; 10];
            let mut col = 0usize;
            let mut s = 0usize;
            for (i, &b) in line.iter().enumerate() {
                if b == b',' && col < 9 {
                    f_start[col] = s;
                    f_end[col] = i;
                    col += 1;
                    s = i + 1;
                }
            }
            if col < 10 {
                f_start[col] = s;
                f_end[col] = line.len();
                col += 1;
            }
            if col < 9 {
                continue;
            }

            if !cat_bytes.is_empty() && &line[f_start[2]..f_end[2]] != cat_bytes {
                continue;
            }
            if !reg_bytes.is_empty() && &line[f_start[3]..f_end[3]] != reg_bytes {
                continue;
            }
            let amount = parse_fast_i64(&line[f_start[6]..f_end[6]]);
            if amount < min_amount {
                continue;
            }

            matched_rows += 1;
            sum_amount += amount;

            if top.len() < limit || amount > min_top {
                top.push(TxSample {
                    id: parse_fast_i64(&line[f_start[0]..f_end[0]]),
                    customer_code: String::from_utf8_lossy(&line[f_start[1]..f_end[1]]).into_owned(),
                    category: String::from_utf8_lossy(&line[f_start[2]..f_end[2]]).into_owned(),
                    region: String::from_utf8_lossy(&line[f_start[3]..f_end[3]]).into_owned(),
                    amount_cents: amount,
                    created_date: String::from_utf8_lossy(&line[f_start[8]..f_end[8]]).into_owned(),
                });
                top.sort_by(|a, b| {
                    b.amount_cents
                        .cmp(&a.amount_cents)
                        .then_with(|| a.id.cmp(&b.id))
                });
                if top.len() > limit {
                    top.truncate(limit);
                }
                min_top = top.last().map(|x| x.amount_cents).unwrap_or(-1);
            }
        }

        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let avg = if matched_rows > 0 {
            ((sum_amount as f64 / matched_rows as f64) * 100.0).round() / 100.0
        } else {
            0.0
        };

        Ok(BenchmarkResult {
            engine: "csv",
            language: "rust",
            file_bytes: meta.len(),
            total_rows,
            matched_rows,
            sum_amount_cents: sum_amount,
            avg_amount_cents: avg,
            elapsed_ms: (elapsed_ms * 1000.0).round() / 1000.0,
            rss_mb: get_rss_mb(),
            sample: top,
        })
    })
    .await;

    match result {
        Ok(Ok(res)) => {
            let msg = format!("csv bench matched={} in {:.2}ms", res.matched_rows, res.elapsed_ms);
            let (resp, d) = json_with_timing(StatusCode::OK, start, res);
            write_log(&state, "GET", "/api/benchmark/csv", 200, d, msg);
            resp
        }
        Ok(Err(e)) => {
            let (resp, d) = json_with_timing(StatusCode::INTERNAL_SERVER_ERROR, start, serde_json::json!({"error": e}));
            write_log(&state, "GET", "/api/benchmark/csv", 500, d, e);
            resp
        }
        Err(e) => {
            let (resp, d) = json_with_timing(StatusCode::INTERNAL_SERVER_ERROR, start, serde_json::json!({"error": e.to_string()}));
            write_log(&state, "GET", "/api/benchmark/csv", 500, d, e.to_string());
            resp
        }
    }
}

async fn benchmark_sqlite(
    State(state): State<AppState>,
    Query(q): Query<BenchQuery>,
) -> Response {
    let start = Instant::now();
    let db_path = state.data_dir.join("transactions.sqlite");
    let category = q.category.unwrap_or_default();
    let region = q.region.unwrap_or_default();
    let min_amount = q.min_amount.unwrap_or(0);
    let limit = q.limit.unwrap_or(10).clamp(1, 100) as i64;

    let result = tokio::task::spawn_blocking(move || -> Result<BenchmarkResult, String> {
        let meta = fs::metadata(&db_path).map_err(|e| e.to_string())?;
        let t0 = Instant::now();

        let conn = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| e.to_string())?;

        let total_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;

        let mut conds = vec!["amount_cents >= ?"];
        let mut params_vec: Vec<rusqlite::types::Value> = vec![min_amount.into()];
        if !category.is_empty() {
            conds.push("category = ?");
            params_vec.push(category.into());
        }
        if !region.is_empty() {
            conds.push("region = ?");
            params_vec.push(region.into());
        }
        let where_clause = conds.join(" AND ");

        let agg_sql = format!(
            "SELECT COUNT(*), COALESCE(SUM(amount_cents), 0) FROM transactions WHERE {}",
            where_clause
        );
        let (matched_rows, sum_amount): (i64, i64) = conn
            .query_row(&agg_sql, params_from_iter(params_vec.iter()), |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(|e| e.to_string())?;

        let sample_sql = format!(
            "SELECT id, customer_code, category, region, amount_cents, created_date FROM transactions WHERE {} ORDER BY amount_cents DESC, id ASC LIMIT ?",
            where_clause
        );
        let mut sample_params = params_vec;
        sample_params.push(limit.into());

        let mut stmt = conn.prepare(&sample_sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(sample_params.iter()), |r| {
                Ok(TxSample {
                    id: r.get(0)?,
                    customer_code: r.get(1)?,
                    category: r.get(2)?,
                    region: r.get(3)?,
                    amount_cents: r.get(4)?,
                    created_date: r.get(5)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut sample = Vec::new();
        for row in rows {
            if let Ok(item) = row {
                sample.push(item);
            }
        }

        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let avg = if matched_rows > 0 {
            ((sum_amount as f64 / matched_rows as f64) * 100.0).round() / 100.0
        } else {
            0.0
        };

        Ok(BenchmarkResult {
            engine: "sqlite",
            language: "rust",
            file_bytes: meta.len(),
            total_rows,
            matched_rows,
            sum_amount_cents: sum_amount,
            avg_amount_cents: avg,
            elapsed_ms: (elapsed_ms * 1000.0).round() / 1000.0,
            rss_mb: get_rss_mb(),
            sample,
        })
    })
    .await;

    match result {
        Ok(Ok(res)) => {
            let msg = format!("sqlite bench matched={} in {:.2}ms", res.matched_rows, res.elapsed_ms);
            let (resp, d) = json_with_timing(StatusCode::OK, start, res);
            write_log(&state, "GET", "/api/benchmark/sqlite", 200, d, msg);
            resp
        }
        Ok(Err(e)) => {
            let (resp, d) = json_with_timing(StatusCode::INTERNAL_SERVER_ERROR, start, serde_json::json!({"error": e}));
            write_log(&state, "GET", "/api/benchmark/sqlite", 500, d, e);
            resp
        }
        Err(e) => {
            let (resp, d) = json_with_timing(StatusCode::INTERNAL_SERVER_ERROR, start, serde_json::json!({"error": e.to_string()}));
            write_log(&state, "GET", "/api/benchmark/sqlite", 500, d, e.to_string());
            resp
        }
    }
}

#[tokio::main]
async fn main() {
    let port = std::env::var("PORT").unwrap_or_else(|_| "8004".into());
    let db_name = std::env::var("DB_NAME").unwrap_or_else(|_| "pizzaria_rust.sqlite".into());
    let db_path = PathBuf::from(
        std::env::var("DB_PATH").unwrap_or_else(|_| "/dbs/pizzaria_rust.sqlite".into()),
    );
    let data_dir = PathBuf::from(std::env::var("DATA_DIR").unwrap_or_else(|_| "/data".into()));
    let log_dir = PathBuf::from(std::env::var("LOG_DIR").unwrap_or_else(|_| "/logs".into()));
    let _ = fs::create_dir_all(&log_dir);
    let log_path = log_dir.join("rust.log");

    let tpl = fs::read_to_string("/frontend/pizzaria.html")
        .expect("failed to read /frontend/pizzaria.html");
    let frontend_html = tpl
        .replace("{{LANG_NAME}}", "Rust")
        .replace("{{LANG_UPPER}}", "RUST")
        .replace("{{DB_NAME}}", &db_name)
        .replace("{{LANG_COLOR}}", "#f59e0b");

    let conn = init_sqlite(&db_path);

    let state = AppState {
        db: Arc::new(Mutex::new(conn)),
        data_dir,
        log_path,
        log_lock: Arc::new(Mutex::new(())),
        frontend_html,
        db_name: db_name.clone(),
    };

    write_log(
        &state,
        "BOOT",
        "/",
        200,
        0.0,
        format!("Rust service started on :{} (sqlite)", port),
    );

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let app = Router::new()
        .route("/", get(frontend))
        .route("/health", get(health))
        .route("/api/pizzas", get(list_pizzas).post(create_pizza))
        .route(
            "/api/pizzas/{id}",
            get(get_pizza).put(update_pizza).delete(delete_pizza),
        )
        .route("/api/benchmark/csv", get(benchmark_csv))
        .route("/api/benchmark/sqlite", get(benchmark_sqlite))
        .layer(cors)
        .with_state(state);

    let addr = format!("0.0.0.0:{}", port);
    println!("[rust] Listening on {} (db={})", addr, db_name);
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
