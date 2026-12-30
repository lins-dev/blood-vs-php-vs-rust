# La Fornace — Polyglot Benchmark Lab (Blood vs PHP 8.4 vs Rust)

Laboratório comparativo em Docker que implementa o mesmo sistema de cadastro de pizzaria (**La Fornace**) e uma bateria de benchmarks de leitura/filtragem pesada em três linguagens diferentes, cada uma com seu próprio banco **SQLite** isolado e interface unificada baseada em um Design System `.pen`.

## Linguagens & Stacks Comparadas

| Serviço | Linguagem / Runtime | Banco de Dados | Porta |
| :--- | :--- | :--- | :---: |
| `blood-api` | **Blood 0.0.28** (`http` + `bsqlite` nativo, compilado com `--release --opt=3 --lto=thin`) | `dbs/pizzaria_blood.sqlite` | `8001` |
| `php-api` | **PHP 8.4** (CLI server multi-worker + OPcache/JIT + PDO SQLite + `illuminate/support`) | `dbs/pizzaria_php.sqlite` | `8003` |
| `rust-api` | **Rust 1.86** (Axum + Tokio + `rusqlite` bundled, `--release` com `opt-level=3`, `lto="thin"`) | `dbs/pizzaria_rust.sqlite` | `8004` |
| `dashboard` | **Node 22 Alpine** (painel comparativo com Chart.js, Tailwind CSS e visualizador de logs NDJSON) | — | `8080` |

## Recursos do Projeto

- **CRUD completo de Pizzaria** (`GET`, `POST`, `PUT`, `DELETE` em `/api/pizzas`) com busca normalizada sem acentos (`name_normalized`), banco SQLite dedicado por serviço e *seed* automático de 5 pizzas na inicialização.
- **Design System `.pen` unificado:** definido em `design/pizzaria-benchmark.pen` e aplicado igualmente em todos os frontends (`frontend/pizzaria.html`) e no dashboard (`dashboard/index.html`) com Tailwind CSS.
- **Benchmarks de alta carga (650.000 linhas):**
  - **CSV (~56 MB):** leitura, parsing e filtragem em memória/stream (`GET /api/benchmark/csv`).
  - **SQLite (~71 MB):** consulta indexada, agregação e ordenação (`GET /api/benchmark/sqlite`).
  - **CRUD SQLite:** ciclos completos `POST → GET → PUT → DELETE` no banco dedicado.
  - **Concorrência HTTP:** rajada concorrente de requisições `GET /api/pizzas` (req/s, P50, P95, P99).
  - **Validação automática de integridade:** o dashboard confere se todas as linguagens retornam exatamente o mesmo total de linhas filtradas e o mesmo somatório.
- **Logs unificados em tempo real:** cada serviço grava logs estruturados em NDJSON (`logs/blood.log`, `logs/php.log`, `logs/rust.log`) com método, rota, status, duração em ms e memória RSS.

## Estrutura de Pastas

```text
.
├── dashboard/              # Servidor Node.js e UI do painel comparativo (:8080)
├── data/                   # Datasets gerados (transactions.csv e transactions.sqlite - ignorados no Git)
├── dbs/                    # Bancos SQLite isolados de cada serviço (gerados em runtime)
├── design/                 # Design System em formato .pen (pizzaria-benchmark.pen)
├── frontend/               # Template HTML + Tailwind compartilhado pelas 3 APIs
├── logs/                   # Logs NDJSON por serviço (gerados em runtime)
├── scripts/                # Gerador determinístico de datasets (generate_dataset.py)
├── services/
│   ├── blood/              # API em Blood 0.0.28 + Dockerfile.base e Dockerfile
│   ├── php/                # API em PHP 8.4 + composer.json + Dockerfile
│   └── rust/               # API em Rust 1.86 + Cargo.toml + Dockerfile
└── docker-compose.yml
```

## Pré-requisitos

- **Docker** e **Docker Compose** (v2+)

Não é necessário instalar Blood, PHP, Rust, Python ou Node.js na máquina host — tudo roda via containers Docker.

## Como Rodar do Zero

### 1. Gerar os datasets de benchmark (~56 MB CSV + ~71 MB SQLite)

Como os arquivos gerados em `data/` são grandes, eles não são versionados no Git. Gere os 650.000 registros determinísticos via Docker:

```bash
mkdir -p data dbs logs
docker run --rm \
  -v "$PWD/data:/data" \
  -v "$PWD/scripts:/scripts:ro" \
  python:3.12-alpine \
  python3 /scripts/generate_dataset.py
```

### 2. Construir a imagem base da linguagem Blood

O `services/blood/Dockerfile` usa a imagem local `blood-lang-base:latest` com o compilador Blood instalado:

```bash
docker build \
  -f services/blood/Dockerfile.base \
  -t blood-lang-base:latest \
  services/blood
```

### 3. Compilar os serviços e subir a stack

Recomenda-se compilar os serviços sequencialmente para evitar picos simultâneos de CPU/RAM (principalmente durante a compilação release de Blood e Rust):

```bash
docker compose build dashboard
docker compose build php-api
docker compose build blood-api
docker compose build rust-api
docker compose up -d
```

Verifique se todos os containers estão ativos:

```bash
docker compose ps
```

## URLs de Acesso

- **Dashboard Comparativo & Logs:** http://localhost:8080
- **Pizzaria — Blood 0.0.28:** http://localhost:8001
- **Pizzaria — PHP 8.4:** http://localhost:8003
- **Pizzaria — Rust 1.86:** http://localhost:8004

## Endpoints Disponíveis em Cada API

| Método | Rota | Descrição |
| :--- | :--- | :--- |
| `GET` | `/` | Frontend HTML + Tailwind da pizzaria |
| `GET` | `/health` | Status do serviço, banco SQLite e consumo de memória RSS |
| `GET` | `/api/pizzas?search=&category=` | Lista/filtra pizzas (busca normalizada sem acentos) |
| `POST` | `/api/pizzas` | Cadastra nova pizza |
| `GET` | `/api/pizzas/{id}` | Busca pizza por ID |
| `PUT` | `/api/pizzas/{id}` | Atualiza pizza |
| `DELETE` | `/api/pizzas/{id}` | Remove pizza |
| `GET` | `/api/benchmark/csv` | Benchmark de leitura/filtro no CSV (parâmetros: `category`, `region`, `min_amount`, `limit`) |
| `GET` | `/api/benchmark/sqlite` | Benchmark de consulta/agregação no SQLite (mesmos parâmetros) |

## Resultados de Referência

Medição obtida com o dataset padrão (`category=Electronics`, `region=South`, `min_amount=100000`, `matched_rows=9.964`, `sum_amount_cents=1.748.034.163`):

| Linguagem | CSV 56 MB | SQLite 71 MB | CRUD SQLite (20 ciclos) | HTTP (200 reqs, conc. 20) | HTTP P95 |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **Rust 1.86** | 71,34 ms | 5,03 ms | 4,33 ms/ciclo | 2.750,5 req/s | 11,78 ms |
| **Blood 0.0.28** | 113,04 ms | 61,43 ms | 9,81 ms/ciclo | 2.433,3 req/s | 15,49 ms |
| **PHP 8.4 (JIT)** | 172,55 ms | 10,34 ms | 10,68 ms/ciclo | 1.333,0 req/s | 27,21 ms |

> Nota: no benchmark SQLite, PHP e Rust utilizam `libsqlite3` (C), enquanto o Blood utiliza `bsqlite` (implementação nativa de SQLite escrita inteiramente em Blood).

## Comandos Úteis

```bash
# Ver logs dos containers
docker compose logs -f

# Parar os containers
docker compose down

# Resetar os bancos SQLite da pizzaria e os logs
rm -f dbs/*.sqlite* logs/*.log
docker compose restart
```
