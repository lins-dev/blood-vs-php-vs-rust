<?php
declare(strict_types=1);

require_once __DIR__ . '/vendor/autoload.php';

use Illuminate\Support\Str;

$reqStart = hrtime(true);

$method = $_SERVER['REQUEST_METHOD'] ?? 'GET';
$uri = $_SERVER['REQUEST_URI'] ?? '/';
$path = parse_url($uri, PHP_URL_PATH) ?: '/';

$dbName = getenv('DB_NAME') ?: 'pizzaria_php.sqlite';
$dbPath = getenv('DB_PATH') ?: '/dbs/pizzaria_php.sqlite';
$dataDir = getenv('DATA_DIR') ?: '/data';
$logDir = getenv('LOG_DIR') ?: '/logs';

header('Access-Control-Allow-Origin: *');
header('Access-Control-Allow-Methods: GET, POST, PUT, DELETE, OPTIONS');
header('Access-Control-Allow-Headers: Content-Type, Authorization');
header('Access-Control-Expose-Headers: X-Response-Time-Ms, X-Language');
header('X-Language: php');

if ($method === 'OPTIONS') {
    http_response_code(204);
    exit;
}

function getRssMb(): float {
    $statm = @file_get_contents('/proc/self/statm');
    if ($statm === false) {
        return round(memory_get_usage(true) / (1024 * 1024), 2);
    }
    $parts = preg_split('/\s+/', trim($statm));
    $pages = isset($parts[1]) ? (int)$parts[1] : 0;
    return round(($pages * 4096) / (1024 * 1024), 2);
}

function writeLog(string $logDir, string $method, string $path, int $status, float $durMs, string $msg): void {
    if (!is_dir($logDir)) {
        @mkdir($logDir, 0755, true);
    }
    $entry = json_encode([
        'timestamp' => gmdate('Y-m-d\TH:i:s.v\Z'),
        'service' => 'php',
        'method' => $method,
        'path' => $path,
        'status' => $status,
        'duration_ms' => round($durMs, 3),
        'rss_mb' => getRssMb(),
        'message' => $msg,
    ], JSON_UNESCAPED_SLASHES) . "\n";
    @file_put_contents($logDir . '/php.log', $entry, FILE_APPEND | LOCK_EX);
}

function sendJson(int $status, mixed $payload, int $reqStart, string $logDir, string $method, string $path, string $logMsg = '', bool $log = true): never {
    $durMs = (hrtime(true) - $reqStart) / 1_000_000;
    header('Content-Type: application/json; charset=utf-8');
    header('X-Response-Time-Ms: ' . number_format($durMs, 3, '.', ''));
    http_response_code($status);
    echo json_encode($payload, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES);
    if ($log) {
        writeLog($logDir, $method, $path, $status, $durMs, $logMsg);
    }
    exit;
}

function getDb(string $dbPath): PDO {
    static $pdo = null;
    if ($pdo instanceof PDO) {
        return $pdo;
    }
    $dir = dirname($dbPath);
    if (!is_dir($dir)) {
        @mkdir($dir, 0775, true);
    }
    $pdo = new PDO('sqlite:' . $dbPath, null, null, [
        PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
        PDO::ATTR_DEFAULT_FETCH_MODE => PDO::FETCH_ASSOC,
    ]);
    $pdo->exec('PRAGMA journal_mode = WAL;');
    $pdo->exec('PRAGMA busy_timeout = 5000;');
    $pdo->exec('
        CREATE TABLE IF NOT EXISTS pizzas (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            name_normalized TEXT NOT NULL,
            category TEXT NOT NULL,
            size TEXT NOT NULL DEFAULT \'G\',
            price_cents INTEGER NOT NULL,
            ingredients TEXT NOT NULL,
            available INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL DEFAULT \'\'
        );
        CREATE INDEX IF NOT EXISTS idx_pizzas_name_norm ON pizzas (name_normalized);
        CREATE INDEX IF NOT EXISTS idx_pizzas_category ON pizzas (category);
    ');

    $cnt = (int)$pdo->query('SELECT COUNT(*) FROM pizzas')->fetchColumn();
    if ($cnt === 0) {
        $now = gmdate('Y-m-d\TH:i:s\Z');
        $seeds = [
            ['Margherita Clássica', 'Tradicional', 'G', 4990, 'Molho San Marzano, mussarela de búfala, manjericão fresco e azeite extravirgem'],
            ['Calabresa Artesanal', 'Tradicional', 'G', 5290, 'Molho de tomate, calabresa defumada fatiada, cebola roxa e orégano'],
            ['Quatro Queijos Trufada', 'Especial', 'G', 6490, 'Mussarela, gorgonzola, parmesão 24 meses, catupiry e azeite trufado'],
            ['Rúcula com Tomate Seco', 'Vegana', 'M', 5690, 'Molho artesanal, queijo vegetal de castanha, tomate seco e rúcula selvagem'],
            ['Chocolate Belga com Morango', 'Doce', 'M', 5990, 'Ganache de chocolate meio amargo belga, morangos frescos e raspas de chocolate'],
        ];
        $ins = $pdo->prepare('INSERT INTO pizzas (name, name_normalized, category, size, price_cents, ingredients, available, created_at) VALUES (?, ?, ?, ?, ?, ?, 1, ?)');
        foreach ($seeds as $s) {
            $ins->execute([$s[0], normalizeName($s[0]), $s[1], $s[2], $s[3], $s[4], $now]);
        }
    }
    return $pdo;
}

function normalizeName(string $value): string {
    return Str::lower(Str::ascii(trim($value)));
}

// Frontend HTML seguindo design/pizzaria-benchmark.pen
if ($path === '/' && $method === 'GET') {
    $html = file_get_contents('/frontend/pizzaria.html');
    $html = str_replace(
        ['{{LANG_NAME}}', '{{LANG_UPPER}}', '{{DB_NAME}}', '{{LANG_COLOR}}'],
        ['PHP 8.4', 'PHP 8.4', $dbName, '#8b5cf6'],
        $html
    );
    header('Content-Type: text/html; charset=utf-8');
    echo $html;
    exit;
}

// Health check
if ($path === '/health') {
    try {
        $pdo = getDb($dbPath);
        $pdo->query('SELECT 1');
        sendJson(200, [
            'status' => 'ok',
            'language' => 'php',
            'version' => 'PHP ' . PHP_VERSION,
            'database' => $dbName,
            'db_state' => 'connected (sqlite)',
            'rss_mb' => getRssMb(),
        ], $reqStart, $logDir, $method, $path, '', false);
    } catch (Throwable $e) {
        sendJson(503, [
            'status' => 'error',
            'language' => 'php',
            'database' => $dbName,
            'db_state' => $e->getMessage(),
        ], $reqStart, $logDir, $method, $path, $e->getMessage());
    }
}

// CRUD /api/pizzas
if ($path === '/api/pizzas') {
    try {
        $pdo = getDb($dbPath);
        if ($method === 'GET') {
            $search = isset($_GET['search']) ? normalizeName((string)$_GET['search']) : '';
            $category = isset($_GET['category']) ? trim((string)$_GET['category']) : '';

            $sql = 'SELECT id, name, name_normalized, category, size, price_cents, ingredients, available, created_at FROM pizzas WHERE 1=1';
            $params = [];
            if ($search !== '') {
                $sql .= ' AND name_normalized LIKE :search';
                $params[':search'] = '%' . $search . '%';
            }
            if ($category !== '') {
                $sql .= ' AND category = :category';
                $params[':category'] = $category;
            }
            $sql .= ' ORDER BY id DESC';

            $stmt = $pdo->prepare($sql);
            $stmt->execute($params);
            $rows = $stmt->fetchAll();
            foreach ($rows as &$r) {
                $r['id'] = (int)$r['id'];
                $r['price_cents'] = (int)$r['price_cents'];
                $r['available'] = (bool)$r['available'];
            }
            unset($r);
            sendJson(200, $rows, $reqStart, $logDir, $method, $path, 'listed ' . count($rows) . ' pizzas');
        }

        if ($method === 'POST') {
            $in = json_decode(file_get_contents('php://input') ?: '{}', true);
            if (!is_array($in) || empty(trim((string)($in['name'] ?? '')))) {
                sendJson(400, ['error' => 'name required'], $reqStart, $logDir, $method, $path, 'name required');
            }
            $name = trim((string)$in['name']);
            $norm = normalizeName($name);
            $category = (string)($in['category'] ?? 'Tradicional');
            $size = (string)($in['size'] ?? 'G');
            $priceCents = (int)($in['price_cents'] ?? 0);
            $ingredients = (string)($in['ingredients'] ?? '');
            $available = array_key_exists('available', $in) ? (bool)$in['available'] : true;
            $now = gmdate('Y-m-d\TH:i:s\Z');

            $stmt = $pdo->prepare('
                INSERT INTO pizzas (name, name_normalized, category, size, price_cents, ingredients, available, created_at)
                VALUES (:name, :norm, :category, :size, :price_cents, :ingredients, :available, :created_at)
            ');
            $stmt->bindValue(':name', $name);
            $stmt->bindValue(':norm', $norm);
            $stmt->bindValue(':category', $category);
            $stmt->bindValue(':size', $size);
            $stmt->bindValue(':price_cents', $priceCents, PDO::PARAM_INT);
            $stmt->bindValue(':ingredients', $ingredients);
            $stmt->bindValue(':available', $available ? 1 : 0, PDO::PARAM_INT);
            $stmt->bindValue(':created_at', $now);
            $stmt->execute();
            $id = (int)$pdo->lastInsertId();

            $row = [
                'id' => $id,
                'name' => $name,
                'name_normalized' => $norm,
                'category' => $category,
                'size' => $size,
                'price_cents' => $priceCents,
                'ingredients' => $ingredients,
                'available' => $available,
                'created_at' => $now,
            ];

            sendJson(201, $row, $reqStart, $logDir, $method, $path, "created pizza #{$id}");
        }

        sendJson(405, ['error' => 'method not allowed'], $reqStart, $logDir, $method, $path, 'method not allowed');
    } catch (Throwable $e) {
        sendJson(500, ['error' => $e->getMessage()], $reqStart, $logDir, $method, $path, $e->getMessage());
    }
}

// CRUD /api/pizzas/{id}
if (preg_match('#^/api/pizzas/(\d+)$#', $path, $m)) {
    $id = (int)$m[1];
    try {
        $pdo = getDb($dbPath);
        if ($method === 'GET') {
            $stmt = $pdo->prepare('SELECT id, name, name_normalized, category, size, price_cents, ingredients, available, created_at FROM pizzas WHERE id = :id');
            $stmt->execute([':id' => $id]);
            $row = $stmt->fetch();
            if (!$row) {
                sendJson(404, ['error' => 'not found'], $reqStart, $logDir, $method, $path, 'not found');
            }
            $row['id'] = (int)$row['id'];
            $row['price_cents'] = (int)$row['price_cents'];
            $row['available'] = (bool)$row['available'];
            sendJson(200, $row, $reqStart, $logDir, $method, $path, "fetched pizza #{$id}");
        }

        if ($method === 'PUT') {
            $in = json_decode(file_get_contents('php://input') ?: '{}', true);
            if (!is_array($in)) {
                sendJson(400, ['error' => 'invalid json'], $reqStart, $logDir, $method, $path, 'invalid json');
            }
            $name = trim((string)($in['name'] ?? ''));
            $norm = normalizeName($name);
            $category = (string)($in['category'] ?? 'Tradicional');
            $size = (string)($in['size'] ?? 'G');
            $priceCents = (int)($in['price_cents'] ?? 0);
            $ingredients = (string)($in['ingredients'] ?? '');
            $available = array_key_exists('available', $in) ? (bool)$in['available'] : true;

            $stmt = $pdo->prepare('
                UPDATE pizzas
                SET name = :name, name_normalized = :norm, category = :category, size = :size,
                    price_cents = :price_cents, ingredients = :ingredients, available = :available
                WHERE id = :id
            ');
            $stmt->bindValue(':name', $name);
            $stmt->bindValue(':norm', $norm);
            $stmt->bindValue(':category', $category);
            $stmt->bindValue(':size', $size);
            $stmt->bindValue(':price_cents', $priceCents, PDO::PARAM_INT);
            $stmt->bindValue(':ingredients', $ingredients);
            $stmt->bindValue(':available', $available ? 1 : 0, PDO::PARAM_INT);
            $stmt->bindValue(':id', $id, PDO::PARAM_INT);
            $stmt->execute();
            if ($stmt->rowCount() === 0) {
                sendJson(404, ['error' => 'not found'], $reqStart, $logDir, $method, $path, 'not found');
            }

            $getStmt = $pdo->prepare('SELECT id, name, name_normalized, category, size, price_cents, ingredients, available, created_at FROM pizzas WHERE id = :id');
            $getStmt->execute([':id' => $id]);
            $row = $getStmt->fetch();
            $row['id'] = (int)$row['id'];
            $row['price_cents'] = (int)$row['price_cents'];
            $row['available'] = (bool)$row['available'];
            sendJson(200, $row, $reqStart, $logDir, $method, $path, "updated pizza #{$id}");
        }

        if ($method === 'DELETE') {
            $stmt = $pdo->prepare('DELETE FROM pizzas WHERE id = :id');
            $stmt->execute([':id' => $id]);
            if ($stmt->rowCount() === 0) {
                sendJson(404, ['error' => 'not found'], $reqStart, $logDir, $method, $path, 'not found');
            }
            sendJson(200, ['deleted' => true, 'id' => $id], $reqStart, $logDir, $method, $path, "deleted pizza #{$id}");
        }

        sendJson(405, ['error' => 'method not allowed'], $reqStart, $logDir, $method, $path, 'method not allowed');
    } catch (Throwable $e) {
        sendJson(500, ['error' => $e->getMessage()], $reqStart, $logDir, $method, $path, $e->getMessage());
    }
}

// Benchmark CSV (~56 MB)
if ($path === '/api/benchmark/csv' && $method === 'GET') {
    $category = (string)($_GET['category'] ?? '');
    $region = (string)($_GET['region'] ?? '');
    $minAmount = (int)($_GET['min_amount'] ?? 0);
    $limit = (int)($_GET['limit'] ?? 10);
    if ($limit <= 0 || $limit > 100) {
        $limit = 10;
    }

    $csvPath = $dataDir . '/transactions.csv';
    if (!is_file($csvPath)) {
        sendJson(500, ['error' => 'CSV not found'], $reqStart, $logDir, $method, $path, 'CSV not found');
    }
    $fileBytes = filesize($csvPath) ?: 0;

    $t0 = hrtime(true);
    $fh = fopen($csvPath, 'rb');
    if ($fh === false) {
        sendJson(500, ['error' => 'failed to open csv'], $reqStart, $logDir, $method, $path, 'open failed');
    }
    fgets($fh);

    $totalRows = 0;
    $matchedRows = 0;
    $sumAmount = 0;
    $top = [];
    $minTopAmount = -1;
    $hasCat = $category !== '';
    $hasReg = $region !== '';

    while (($line = fgets($fh)) !== false) {
        if ($line === "\n" || $line === '') {
            continue;
        }
        $totalRows++;
        $cols = explode(',', $line, 10);
        if (count($cols) < 9) {
            continue;
        }
        if ($hasCat && $cols[2] !== $category) {
            continue;
        }
        if ($hasReg && $cols[3] !== $region) {
            continue;
        }
        $amount = (int)$cols[6];
        if ($amount < $minAmount) {
            continue;
        }
        $matchedRows++;
        $sumAmount += $amount;

        if (count($top) < $limit || $amount > $minTopAmount) {
            $top[] = [
                'id' => (int)$cols[0],
                'customer_code' => $cols[1],
                'category' => $cols[2],
                'region' => $cols[3],
                'amount_cents' => $amount,
                'created_date' => $cols[8],
            ];
            usort($top, static function (array $a, array $b): int {
                if ($a['amount_cents'] !== $b['amount_cents']) {
                    return $b['amount_cents'] <=> $a['amount_cents'];
                }
                return $a['id'] <=> $b['id'];
            });
            if (count($top) > $limit) {
                array_pop($top);
            }
            $minTopAmount = $top[count($top) - 1]['amount_cents'];
        }
    }
    fclose($fh);

    $elapsedMs = (hrtime(true) - $t0) / 1_000_000;
    $avg = $matchedRows > 0 ? round($sumAmount / $matchedRows, 2) : 0.0;

    sendJson(200, [
        'engine' => 'csv',
        'language' => 'php',
        'file_bytes' => $fileBytes,
        'total_rows' => $totalRows,
        'matched_rows' => $matchedRows,
        'sum_amount_cents' => $sumAmount,
        'avg_amount_cents' => $avg,
        'elapsed_ms' => round($elapsedMs, 3),
        'rss_mb' => getRssMb(),
        'sample' => $top,
    ], $reqStart, $logDir, $method, $path, sprintf('csv bench matched=%d in %.2fms', $matchedRows, $elapsedMs));
}

// Benchmark SQLite (~71 MB)
if ($path === '/api/benchmark/sqlite' && $method === 'GET') {
    $category = (string)($_GET['category'] ?? '');
    $region = (string)($_GET['region'] ?? '');
    $minAmount = (int)($_GET['min_amount'] ?? 0);
    $limit = (int)($_GET['limit'] ?? 10);
    if ($limit <= 0 || $limit > 100) {
        $limit = 10;
    }

    $benchDbPath = $dataDir . '/transactions.sqlite';
    if (!is_file($benchDbPath)) {
        sendJson(500, ['error' => 'SQLite file not found'], $reqStart, $logDir, $method, $path, 'SQLite not found');
    }
    $fileBytes = filesize($benchDbPath) ?: 0;

    $t0 = hrtime(true);
    try {
        $sdb = new SQLite3($benchDbPath, SQLITE3_OPEN_READONLY);
        $totalRows = (int)$sdb->querySingle('SELECT COUNT(*) FROM transactions');

        $conds = ['amount_cents >= :min_amount'];
        if ($category !== '') {
            $conds[] = 'category = :category';
        }
        if ($region !== '') {
            $conds[] = 'region = :region';
        }
        $where = implode(' AND ', $conds);

        $aggStmt = $sdb->prepare("SELECT COUNT(*) AS cnt, COALESCE(SUM(amount_cents), 0) AS sum_amt FROM transactions WHERE {$where}");
        $aggStmt->bindValue(':min_amount', $minAmount, SQLITE3_INTEGER);
        if ($category !== '') {
            $aggStmt->bindValue(':category', $category, SQLITE3_TEXT);
        }
        if ($region !== '') {
            $aggStmt->bindValue(':region', $region, SQLITE3_TEXT);
        }
        $aggRow = $aggStmt->execute()->fetchArray(SQLITE3_ASSOC);
        $matchedRows = (int)($aggRow['cnt'] ?? 0);
        $sumAmount = (int)($aggRow['sum_amt'] ?? 0);

        $sampleStmt = $sdb->prepare("SELECT id, customer_code, category, region, amount_cents, created_date FROM transactions WHERE {$where} ORDER BY amount_cents DESC, id ASC LIMIT :lim");
        $sampleStmt->bindValue(':min_amount', $minAmount, SQLITE3_INTEGER);
        if ($category !== '') {
            $sampleStmt->bindValue(':category', $category, SQLITE3_TEXT);
        }
        if ($region !== '') {
            $sampleStmt->bindValue(':region', $region, SQLITE3_TEXT);
        }
        $sampleStmt->bindValue(':lim', $limit, SQLITE3_INTEGER);

        $res = $sampleStmt->execute();
        $sample = [];
        while ($row = $res->fetchArray(SQLITE3_ASSOC)) {
            $sample[] = [
                'id' => (int)$row['id'],
                'customer_code' => $row['customer_code'],
                'category' => $row['category'],
                'region' => $row['region'],
                'amount_cents' => (int)$row['amount_cents'],
                'created_date' => $row['created_date'],
            ];
        }
        $sdb->close();

        $elapsedMs = (hrtime(true) - $t0) / 1_000_000;
        $avg = $matchedRows > 0 ? round($sumAmount / $matchedRows, 2) : 0.0;

        sendJson(200, [
            'engine' => 'sqlite',
            'language' => 'php',
            'file_bytes' => $fileBytes,
            'total_rows' => $totalRows,
            'matched_rows' => $matchedRows,
            'sum_amount_cents' => $sumAmount,
            'avg_amount_cents' => $avg,
            'elapsed_ms' => round($elapsedMs, 3),
            'rss_mb' => getRssMb(),
            'sample' => $sample,
        ], $reqStart, $logDir, $method, $path, sprintf('sqlite bench matched=%d in %.2fms', $matchedRows, $elapsedMs));
    } catch (Throwable $e) {
        sendJson(500, ['error' => $e->getMessage()], $reqStart, $logDir, $method, $path, $e->getMessage());
    }
}

sendJson(404, ['error' => 'route not found'], $reqStart, $logDir, $method, $path, 'route not found');
