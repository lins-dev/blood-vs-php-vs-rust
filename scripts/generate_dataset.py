#!/usr/bin/env python3
"""
Gera um dataset determinístico grande (~50-60 MB) em CSV e SQLite
para benchmark justo de leitura, parsing e filtragem entre Blood, Go, PHP e Rust.
"""
import csv
import os
import random
import sqlite3
import time

DATA_DIR = os.environ.get("DATA_DIR", "/data")
CSV_PATH = os.path.join(DATA_DIR, "transactions.csv")
SQLITE_PATH = os.path.join(DATA_DIR, "transactions.sqlite")
NUM_ROWS = int(os.environ.get("NUM_ROWS", "650000"))

CATEGORIES = [
    "Electronics", "Apparel", "HomeGarden", "Sports",
    "Books", "Automotive", "Health", "Toys"
]
REGIONS = ["North", "South", "East", "West", "Central"]
STATUSES = ["completed", "pending", "shipped", "refunded"]
PAYMENT_METHODS = ["credit_card", "pix", "debit_card", "boleto", "wire"]


def main():
    os.makedirs(DATA_DIR, exist_ok=True)
    if os.path.exists(CSV_PATH) and os.path.exists(SQLITE_PATH):
        csv_mb = os.path.getsize(CSV_PATH) / (1024 * 1024)
        db_mb = os.path.getsize(SQLITE_PATH) / (1024 * 1024)
        if csv_mb >= 40 and db_mb >= 40:
            print(f"[dataset] Já existente: CSV={csv_mb:.1f} MB, SQLite={db_mb:.1f} MB")
            return

    print(f"[dataset] Gerando {NUM_ROWS:,} registros determinísticos em {DATA_DIR}...")
    t0 = time.perf_counter()
    rng = random.Random(20261230)

    tmp_csv = CSV_PATH + ".tmp"
    tmp_db = SQLITE_PATH + ".tmp"
    if os.path.exists(tmp_db):
        os.remove(tmp_db)

    conn = sqlite3.connect(tmp_db)
    cur = conn.cursor()
    cur.execute("PRAGMA journal_mode = OFF;")
    cur.execute("PRAGMA synchronous = OFF;")
    cur.execute("PRAGMA temp_store = MEMORY;")
    cur.execute("PRAGMA cache_size = 100000;")
    cur.execute("""
        CREATE TABLE transactions (
            id INTEGER PRIMARY KEY,
            customer_code TEXT NOT NULL,
            category TEXT NOT NULL,
            region TEXT NOT NULL,
            status TEXT NOT NULL,
            payment_method TEXT NOT NULL,
            amount_cents INTEGER NOT NULL,
            quantity INTEGER NOT NULL,
            created_date TEXT NOT NULL,
            note TEXT NOT NULL
        );
    """)

    batch = []
    batch_size = 25000

    with open(tmp_csv, "w", newline="", encoding="utf-8") as f:
        writer = csv.writer(f)
        writer.writerow([
            "id", "customer_code", "category", "region", "status",
            "payment_method", "amount_cents", "quantity", "created_date", "note"
        ])

        for i in range(1, NUM_ROWS + 1):
            cat = CATEGORIES[rng.randrange(len(CATEGORIES))]
            reg = REGIONS[rng.randrange(len(REGIONS))]
            st = STATUSES[rng.randrange(len(STATUSES))]
            pm = PAYMENT_METHODS[rng.randrange(len(PAYMENT_METHODS))]
            amount_cents = rng.randint(1500, 250000)  # R$ 15.00 a R$ 2500.00
            qty = rng.randint(1, 12)
            month = rng.randint(1, 12)
            day = rng.randint(1, 28)
            created_date = f"2026-{month:02d}-{day:02d}"
            cust = f"CUST-{rng.randint(100000, 999999)}"
            note = f"order-{i}-{cat[:3].lower()}-{reg[:2].lower()}"

            row = (i, cust, cat, reg, st, pm, amount_cents, qty, created_date, note)
            writer.writerow(row)
            batch.append(row)

            if len(batch) >= batch_size:
                cur.executemany(
                    "INSERT INTO transactions VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    batch,
                )
                batch.clear()

        if batch:
            cur.executemany(
                "INSERT INTO transactions VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                batch,
            )

    # Criar índices para consulta SQLite realista (e também permitir scan filtrado)
    cur.execute("CREATE INDEX idx_tx_cat_reg_amt ON transactions (category, region, amount_cents);")
    conn.commit()
    conn.close()

    os.replace(tmp_csv, CSV_PATH)
    os.replace(tmp_db, SQLITE_PATH)

    elapsed = time.perf_counter() - t0
    csv_mb = os.path.getsize(CSV_PATH) / (1024 * 1024)
    db_mb = os.path.getsize(SQLITE_PATH) / (1024 * 1024)
    print(f"[dataset] Concluído em {elapsed:.2f}s | CSV: {csv_mb:.2f} MB | SQLite: {db_mb:.2f} MB")


if __name__ == "__main__":
    main()
