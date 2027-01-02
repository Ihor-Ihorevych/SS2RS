"""What has to outlive a restart: the servers, the orders, and who has had a demo."""

import contextlib
import json
import sqlite3
from types import SimpleNamespace

_TABLES = """
CREATE TABLE IF NOT EXISTS servers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,  -- a number is never given twice: orders and buttons name it
    key_hash TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,      -- demo or rental
    address_hash TEXT NOT NULL,
    network_hash TEXT NOT NULL,
    user_hash TEXT,          -- the Telegram account it was started from, if it was
    port INTEGER NOT NULL,
    choices TEXT NOT NULL,
    hours INTEGER,           -- of a rental, as ordered
    created REAL NOT NULL,
    seen REAL NOT NULL,      -- when its clock last went
    ready REAL,              -- when it could be joined
    joined REAL,             -- when the first player came
    ends REAL,
    warned INTEGER NOT NULL DEFAULT 0,  -- the last warning given, seconds before the end
    ended REAL,
    why TEXT
);
CREATE TABLE IF NOT EXISTS orders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    payload TEXT NOT NULL UNIQUE,  -- how Telegram names it to us
    key_hash TEXT UNIQUE,    -- of the panel, for a new server
    server_id INTEGER,       -- the server, once there is one; from the start for more hours
    network_hash TEXT NOT NULL,
    choices TEXT NOT NULL,
    hours INTEGER NOT NULL,
    stars INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'open',
    made REAL NOT NULL,
    until REAL NOT NULL,     -- how long its place is held
    link TEXT,
    user INTEGER,            -- these two are what Telegram needs to give Stars back
    charge TEXT UNIQUE,
    paid REAL
);
CREATE TABLE IF NOT EXISTS demos (
    address_hash TEXT PRIMARY KEY,  -- or a Telegram account's
    used INTEGER NOT NULL,
    given_back INTEGER NOT NULL DEFAULT 0  -- once is all
);
CREATE TABLE IF NOT EXISTS empty_starts (network_hash TEXT NOT NULL, at REAL NOT NULL);
CREATE TABLE IF NOT EXISTS switches (name TEXT PRIMARY KEY);  -- those that are on
"""


class Store:
    """One connection; whoever shares it between threads holds a lock of their own."""

    def __init__(self, path):
        self._db = sqlite3.connect(path, check_same_thread=False, isolation_level=None)
        self._db.row_factory = sqlite3.Row
        self._db.executescript("PRAGMA journal_mode = WAL;" + _TABLES)
        self._fields = {t: {row["name"] for row in self._db.execute(f"PRAGMA table_info({t})")} for t in ("servers", "orders")}

    def close(self):
        self._db.close()

    @contextlib.contextmanager
    def together(self):
        """All of it is written, or nothing."""
        self._db.execute("BEGIN IMMEDIATE")
        try:
            yield
        except BaseException:
            self._db.execute("ROLLBACK")
            raise
        self._db.execute("COMMIT")

    @staticmethod
    def _server(row):
        return SimpleNamespace(**dict(row) | {"choices": json.loads(row["choices"])})

    def add(self, *, key_hash, kind, address_hash, network_hash, port, choices, now, user_hash=None, hours=None):
        made = self._db.execute(
            "INSERT INTO servers (key_hash, kind, address_hash, network_hash, user_hash, port, choices, hours, created, seen)"
            " VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (key_hash, kind, address_hash, network_hash, user_hash, port, json.dumps(choices), hours, now, now),
        )
        return made.lastrowid

    def _update(self, table, row_id, fields):
        assert fields and self._fields[table] >= fields.keys()
        if "choices" in fields:
            fields["choices"] = json.dumps(fields["choices"])
        names = ", ".join(f"{name} = ?" for name in fields)
        self._db.execute(f"UPDATE {table} SET {names} WHERE id = ?", (*fields.values(), row_id))

    def update(self, server_id, **fields):
        self._update("servers", server_id, fields)

    def running(self):
        return [self._server(r) for r in self._db.execute("SELECT * FROM servers WHERE ended IS NULL ORDER BY id")]

    def by_key(self, key_hash):
        row = self._db.execute("SELECT * FROM servers WHERE key_hash = ?", (key_hash,)).fetchone()
        return row and self._server(row)

    def by_id(self, server_id):
        row = self._db.execute("SELECT * FROM servers WHERE id = ?", (server_id,)).fetchone()
        return row and self._server(row)

    def last_port(self):
        row = self._db.execute("SELECT port FROM servers ORDER BY id DESC LIMIT 1").fetchone()
        return row and row["port"]

    def add_order(self, **fields):
        assert self._fields["orders"] >= fields.keys()
        fields["choices"] = json.dumps(fields["choices"])
        places = ", ".join("?" * len(fields))
        return self._db.execute(f"INSERT INTO orders ({', '.join(fields)}) VALUES ({places})", (*fields.values(),)).lastrowid

    def update_order(self, order_id, **fields):
        self._update("orders", order_id, fields)

    def _order(self, what, value):
        row = self._db.execute(f"SELECT * FROM orders WHERE {what} = ?", (value,)).fetchone()
        return row and self._server(row)

    def order(self, order_id):
        return self._order("id", order_id)

    def order_by_payload(self, payload):
        return self._order("payload", payload)

    def order_by_charge(self, charge):
        return self._order("charge", charge)

    def order_by_key(self, key_hash):
        return self._order("key_hash", key_hash)

    def orders(self, state):
        return [self._server(r) for r in self._db.execute("SELECT * FROM orders WHERE state = ? ORDER BY id", (state,))]

    def last_orders(self, most):
        return [self._server(r) for r in self._db.execute("SELECT * FROM orders WHERE paid IS NOT NULL ORDER BY id DESC LIMIT ?", (most,))]

    def refund_orders_of(self, server_id):
        self._db.execute("UPDATE orders SET state = 'refund' WHERE server_id = ? AND state IN ('paid', 'served')", (server_id,))

    def holding(self, now, network_hash=None, but=None):
        """The orders that hold a place for a new server, of everybody or of one network."""
        rows = self._db.execute(
            "SELECT * FROM orders WHERE server_id IS NULL AND (state = 'paid' OR (state IN ('open', 'asked') AND until > ?)) AND id IS NOT ?", (now, but)
        )
        return [self._server(r) for r in rows if network_hash in (None, r["network_hash"])]

    def open_orders_of(self, server_id, now):
        """The unpaid orders for more hours on a server."""
        rows = self._db.execute("SELECT * FROM orders WHERE server_id = ? AND state IN ('open', 'asked') AND until > ?", (server_id, now))
        return [self._server(r) for r in rows]

    def unpaid(self, network_hash, since):
        """How many servers were ordered from a network and not paid, though there was a link to pay by."""
        found = self._db.execute(
            "SELECT COUNT(*) FROM orders WHERE network_hash = ? AND key_hash IS NOT NULL AND link IS NOT NULL AND paid IS NULL AND made > ?", (network_hash, since)
        )
        return found.fetchone()[0]

    def end_orders(self, now):
        """Those that nobody paid in time: their password goes too, and who nearly paid."""
        self._db.execute("UPDATE orders SET state = 'over', choices = '{}', user = NULL WHERE state IN ('open', 'asked') AND until <= ?", (now,))

    def use_demo(self, address_hash):
        self._db.execute(
            "INSERT INTO demos (address_hash, used) VALUES (?, 1) ON CONFLICT (address_hash) DO UPDATE SET used = 1",
            (address_hash,),
        )

    def give_back_demo(self, address_hash):
        """They may have another one, but this happens once: who can break a server does not play for ever."""
        self._db.execute(
            "UPDATE demos SET used = 0, given_back = 1 WHERE address_hash = ? AND given_back = 0", (address_hash,)
        )

    def demo_used(self, address_hash):
        return self._db.execute("SELECT 1 FROM demos WHERE used AND address_hash = ?", (address_hash,)).fetchone() is not None

    def free(self, address_hash, network_hash):
        """The machine's owner says that they may have a demo again."""
        self._db.execute("DELETE FROM demos WHERE address_hash = ?", (address_hash,))
        self._db.execute("DELETE FROM empty_starts WHERE network_hash = ?", (network_hash,))

    def free_code(self, code):
        """As `free`, for the one whose hash begins with `code`. Returns whether there is one."""
        return self._db.execute("DELETE FROM demos WHERE substr(address_hash, 1, 8) = ?", (code,)).rowcount > 0

    def switch(self, name, on):
        self._db.execute("INSERT OR IGNORE INTO switches VALUES (?)" if on else "DELETE FROM switches WHERE name = ?", (name,))

    def is_on(self, name):
        return self._db.execute("SELECT 1 FROM switches WHERE name = ?", (name,)).fetchone() is not None

    def add_empty_start(self, network_hash, now):
        self._db.execute("INSERT INTO empty_starts VALUES (?, ?)", (network_hash, now))

    def empty_starts(self, network_hash, since):
        found = self._db.execute("SELECT COUNT(*) FROM empty_starts WHERE network_hash = ? AND at > ?", (network_hash, since))
        return found.fetchone()[0]

    def forget_before(self, time):
        """Servers that ended before `time` and empty starts go. Who has had a demo stays, for good, and of a paid order what a refund needs."""
        self._db.execute("DELETE FROM servers WHERE ended < ?", (time,))
        self._db.execute("DELETE FROM orders WHERE paid IS NULL AND made < ?", (time,))
        self._db.execute("UPDATE orders SET network_hash = '', link = NULL, key_hash = NULL WHERE made < ? AND (key_hash IS NOT NULL OR network_hash != '')", (time,))
        self._db.execute("DELETE FROM empty_starts WHERE at < ?", (time,))
