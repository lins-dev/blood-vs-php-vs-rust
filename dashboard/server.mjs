import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { performance } from 'node:perf_hooks';

const PORT = Number(process.env.PORT || 8080);
const DATA_DIR = process.env.DATA_DIR || '/data';
const LOG_DIR = process.env.LOG_DIR || '/logs';
const DESIGN_PATH = process.env.DESIGN_PATH || '/design/pizzaria-benchmark.pen';

const SERVICES = [
  { id: 'blood', name: 'Blood', version: 'Blood 0.0.28', color: '#ef4444', url: process.env.BLOOD_URL || 'http://blood-api:8001', publicUrl: 'http://localhost:8001', db: 'pizzaria_blood.sqlite' },
  { id: 'php',   name: 'PHP 8.4', version: 'PHP 8.4 (OPcache/JIT)', color: '#8b5cf6', url: process.env.PHP_URL || 'http://php-api:8003', publicUrl: 'http://localhost:8003', db: 'pizzaria_php.sqlite' },
  { id: 'rust',  name: 'Rust', version: 'Rust (Axum + Tokio)', color: '#f59e0b', url: process.env.RUST_URL || 'http://rust-api:8004', publicUrl: 'http://localhost:8004', db: 'pizzaria_rust.sqlite' },
];

const indexHtml = fs.readFileSync(path.join(process.cwd(), 'index.html'), 'utf8');

function sendJson(res, status, data) {
  res.writeHead(status, {
    'Content-Type': 'application/json; charset=utf-8',
    'Access-Control-Allow-Origin': '*',
    'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
    'Access-Control-Allow-Headers': 'Content-Type',
  });
  res.end(JSON.stringify(data));
}

function readBody(req) {
  return new Promise((resolve) => {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      try {
        resolve(JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}'));
      } catch {
        resolve({});
      }
    });
  });
}

function percentile(sorted, p) {
  if (!sorted.length) return 0;
  const idx = Math.min(sorted.length - 1, Math.floor((p / 100) * sorted.length));
  return Number(sorted[idx].toFixed(3));
}

async function fetchJsonWithTimeout(url, options = {}, timeoutMs = 60000) {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), timeoutMs);
  const t0 = performance.now();
  try {
    const res = await fetch(url, { ...options, signal: ctrl.signal });
    const text = await res.text();
    const httpMs = performance.now() - t0;
    let json = null;
    try { json = JSON.parse(text); } catch { json = { raw: text }; }
    return { ok: res.ok, status: res.status, httpMs, data: json };
  } catch (err) {
    return { ok: false, status: 0, httpMs: performance.now() - t0, error: String(err.message || err) };
  } finally {
    clearTimeout(timer);
  }
}

async function handleStatus() {
  const statuses = await Promise.all(SERVICES.map(async (svc) => {
    const r = await fetchJsonWithTimeout(`${svc.url}/health`, {}, 3000);
    return {
      ...svc,
      online: r.ok,
      healthMs: Number(r.httpMs.toFixed(2)),
      details: r.ok ? r.data : { error: r.error || `HTTP ${r.status}` },
    };
  }));

  let csvBytes = 0, sqliteBytes = 0;
  try { csvBytes = fs.statSync(path.join(DATA_DIR, 'transactions.csv')).size; } catch {}
  try { sqliteBytes = fs.statSync(path.join(DATA_DIR, 'transactions.sqlite')).size; } catch {}

  return {
    services: statuses,
    datasets: {
      csv_bytes: csvBytes,
      csv_mb: Number((csvBytes / (1024 * 1024)).toFixed(2)),
      sqlite_bytes: sqliteBytes,
      sqlite_mb: Number((sqliteBytes / (1024 * 1024)).toFixed(2)),
    },
  };
}

function handleLogs(serviceFilter, limit) {
  const entries = [];
  const targets = serviceFilter && serviceFilter !== 'all'
    ? [serviceFilter]
    : ['blood', 'php', 'rust'];

  for (const name of targets) {
    const file = path.join(LOG_DIR, `${name}.log`);
    if (!fs.existsSync(file)) continue;
    try {
      const stat = fs.statSync(file);
      const readSize = Math.min(stat.size, 256 * 1024);
      const fd = fs.openSync(file, 'r');
      const buf = Buffer.alloc(readSize);
      fs.readSync(fd, buf, 0, readSize, stat.size - readSize);
      fs.closeSync(fd);
      const lines = buf.toString('utf8').split('\n').filter(Boolean);
      for (const line of lines.slice(-limit)) {
        try {
          entries.push(JSON.parse(line));
        } catch {}
      }
    } catch {}
  }

  entries.sort((a, b) => String(b.timestamp || '').localeCompare(String(a.timestamp || '')));
  return entries.slice(0, limit);
}

async function runDatasetBench(engine, params) {
  const category = params.category ?? 'Electronics';
  const region = params.region ?? 'South';
  const minAmount = Number(params.min_amount ?? 100000);
  const limit = Number(params.limit ?? 10);
  const runs = Math.max(1, Math.min(5, Number(params.runs ?? 3)));
  const qs = new URLSearchParams({
    category,
    region,
    min_amount: String(minAmount),
    limit: String(limit),
  }).toString();

  const results = [];
  for (const svc of SERVICES) {
    const runTimes = [];
    const httpTimes = [];
    let lastData = null;
    let errMsg = null;

    for (let i = 0; i < runs; i++) {
      const r = await fetchJsonWithTimeout(`${svc.url}/api/benchmark/${engine}?${qs}`, {}, 120000);
      if (!r.ok) {
        errMsg = r.error || JSON.stringify(r.data);
        break;
      }
      lastData = r.data;
      runTimes.push(Number(r.data.elapsed_ms));
      httpTimes.push(Number(r.httpMs));
    }

    if (errMsg || !lastData) {
      results.push({ service: svc.id, name: svc.name, color: svc.color, ok: false, error: errMsg || 'failed' });
    } else {
      const avgServerMs = runTimes.reduce((a, b) => a + b, 0) / runTimes.length;
      const minServerMs = Math.min(...runTimes);
      const avgHttpMs = httpTimes.reduce((a, b) => a + b, 0) / httpTimes.length;
      results.push({
        service: svc.id,
        name: svc.name,
        color: svc.color,
        ok: true,
        runs,
        elapsed_ms: Number(avgServerMs.toFixed(3)),
        min_ms: Number(minServerMs.toFixed(3)),
        http_ms: Number(avgHttpMs.toFixed(3)),
        total_rows: lastData.total_rows,
        matched_rows: lastData.matched_rows,
        sum_amount_cents: lastData.sum_amount_cents,
        avg_amount_cents: lastData.avg_amount_cents,
        file_bytes: lastData.file_bytes,
        rss_mb: lastData.rss_mb,
        sample: lastData.sample || [],
      });
    }
  }

  const okList = results.filter((r) => r.ok);
  const consistent = okList.length > 0 && okList.every(
    (r) => r.matched_rows === okList[0].matched_rows && r.sum_amount_cents === okList[0].sum_amount_cents
  );

  return { engine, params: { category, region, min_amount: minAmount, limit, runs }, consistent, results };
}

async function runCrudBench(params) {
  const cycles = Math.max(5, Math.min(100, Number(params.cycles ?? 20)));
  const results = [];

  for (const svc of SERVICES) {
    const cycleTimes = [];
    let failed = 0;
    const tAll = performance.now();

    for (let i = 0; i < cycles; i++) {
      const tc = performance.now();
      const createRes = await fetchJsonWithTimeout(`${svc.url}/api/pizzas`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          name: `Bench Pizza ${i}`,
          category: 'Especial',
          size: 'G',
          price_cents: 5990 + i,
          ingredients: 'Molho artesanal, mussarela, manjericao',
          available: true,
        }),
      });
      if (!createRes.ok || !createRes.data?.id) {
        failed++;
        continue;
      }
      const id = createRes.data.id;
      const getRes = await fetchJsonWithTimeout(`${svc.url}/api/pizzas/${id}`);
      const putRes = await fetchJsonWithTimeout(`${svc.url}/api/pizzas/${id}`, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          name: `Bench Pizza ${i} Atualizada`,
          category: 'Tradicional',
          size: 'GG',
          price_cents: 6590,
          ingredients: 'Molho artesanal, mussarela, oregano',
          available: true,
        }),
      });
      const delRes = await fetchJsonWithTimeout(`${svc.url}/api/pizzas/${id}`, { method: 'DELETE' });

      if (!getRes.ok || !putRes.ok || !delRes.ok) {
        failed++;
      } else {
        cycleTimes.push(performance.now() - tc);
      }
    }

    const totalMs = performance.now() - tAll;
    const sorted = [...cycleTimes].sort((a, b) => a - b);
    const avgCycleMs = cycleTimes.length ? cycleTimes.reduce((a, b) => a + b, 0) / cycleTimes.length : 0;
    const opsPerSec = totalMs > 0 ? ((cycleTimes.length * 4) / (totalMs / 1000)) : 0;

    results.push({
      service: svc.id,
      name: svc.name,
      color: svc.color,
      ok: cycleTimes.length > 0,
      cycles: cycleTimes.length,
      failed,
      total_ms: Number(totalMs.toFixed(2)),
      avg_cycle_ms: Number(avgCycleMs.toFixed(3)),
      p50_ms: percentile(sorted, 50),
      p95_ms: percentile(sorted, 95),
      ops_per_sec: Number(opsPerSec.toFixed(1)),
    });
  }

  return { cycles, results };
}

async function runThroughputBench(params) {
  const totalRequests = Math.max(20, Math.min(500, Number(params.requests ?? 200)));
  const concurrency = Math.max(1, Math.min(50, Number(params.concurrency ?? 20)));
  const results = [];

  for (const svc of SERVICES) {
    const latencies = [];
    let errors = 0;
    let nextIdx = 0;
    const tAll = performance.now();

    async function worker() {
      while (true) {
        const idx = nextIdx++;
        if (idx >= totalRequests) break;
        const r = await fetchJsonWithTimeout(`${svc.url}/api/pizzas`, {}, 15000);
        if (r.ok) {
          latencies.push(r.httpMs);
        } else {
          errors++;
        }
      }
    }

    const workers = Array.from({ length: concurrency }, () => worker());
    await Promise.all(workers);

    const totalMs = performance.now() - tAll;
    const sorted = [...latencies].sort((a, b) => a - b);
    const avgMs = latencies.length ? latencies.reduce((a, b) => a + b, 0) / latencies.length : 0;
    const reqPerSec = totalMs > 0 ? (latencies.length / (totalMs / 1000)) : 0;

    results.push({
      service: svc.id,
      name: svc.name,
      color: svc.color,
      ok: latencies.length > 0,
      requests: latencies.length,
      errors,
      total_ms: Number(totalMs.toFixed(2)),
      req_per_sec: Number(reqPerSec.toFixed(1)),
      avg_ms: Number(avgMs.toFixed(3)),
      p50_ms: percentile(sorted, 50),
      p95_ms: percentile(sorted, 95),
      p99_ms: percentile(sorted, 99),
    });
  }

  return { requests: totalRequests, concurrency, results };
}

const server = http.createServer(async (req, res) => {
  const urlObj = new URL(req.url, `http://localhost:${PORT}`);
  const pathname = urlObj.pathname;

  if (req.method === 'OPTIONS') {
    res.writeHead(204, {
      'Access-Control-Allow-Origin': '*',
      'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
      'Access-Control-Allow-Headers': 'Content-Type',
    });
    res.end();
    return;
  }

  if (pathname === '/' && req.method === 'GET') {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    res.end(indexHtml);
    return;
  }

  if (pathname === '/api/status' && req.method === 'GET') {
    return sendJson(res, 200, await handleStatus());
  }

  if (pathname === '/api/logs' && req.method === 'GET') {
    const svc = urlObj.searchParams.get('service') || 'all';
    const limit = Math.max(10, Math.min(500, Number(urlObj.searchParams.get('limit') || 150)));
    return sendJson(res, 200, { logs: handleLogs(svc, limit) });
  }

  if (pathname === '/api/design' && req.method === 'GET') {
    try {
      const content = fs.readFileSync(DESIGN_PATH, 'utf8');
      res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
      res.end(content);
    } catch (e) {
      sendJson(res, 404, { error: e.message });
    }
    return;
  }

  if (pathname === '/api/run/csv' && req.method === 'POST') {
    const body = await readBody(req);
    return sendJson(res, 200, await runDatasetBench('csv', body));
  }

  if (pathname === '/api/run/sqlite' && req.method === 'POST') {
    const body = await readBody(req);
    return sendJson(res, 200, await runDatasetBench('sqlite', body));
  }

  if (pathname === '/api/run/crud' && req.method === 'POST') {
    const body = await readBody(req);
    return sendJson(res, 200, await runCrudBench(body));
  }

  if (pathname === '/api/run/throughput' && req.method === 'POST') {
    const body = await readBody(req);
    return sendJson(res, 200, await runThroughputBench(body));
  }

  sendJson(res, 404, { error: 'not found' });
});

server.listen(PORT, '0.0.0.0', () => {
  console.log(`[dashboard] Listening on http://0.0.0.0:${PORT}`);
});
