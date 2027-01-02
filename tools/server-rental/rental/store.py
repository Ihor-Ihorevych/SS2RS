"""What has to outlive a restart: the servers, and who has had a demo."""

import json
import sqlite3
from types import SimpleNamespace

_TABLES = """
CREATE TABLE IF NOT EXISTS servers (
    id INTEGER PRIMARY KEY,
    key_hash TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    address_hash TEXT NOT NULL,
    network_hash TEXT NOT NULL,
    user_hash TEXT,          -- the Telegram account it was started from, if it was
    port INTEGER NOT NULL,
    choices TEXT NOT NULL,
    created REAL NOT NULL,
    seen REAL NOT NULL,      -- when its clock last went
    ready REAL,              -- when it could be joined
    joined REAL,             -- when the first player came
    ends REAL,
    warned INTEGER NOT NULL DEFAULT 0,  -- the last warning given, seconds before the end
    ended REAL,
    why TEXT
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
        self._fields = {row["name"] for row in self._db.execute("PRAGMA table_info(servers)")}

    def close(self):
        self._db.close()

    @staticmethod
    def _server(row):
        return SimpleNamespace(**dict(row) | {"choices": json.loads(row["choices"])})

    def add(self, *, key_hash, kind, address_hash, network_hash, port, choices, now, user_hash=None):
        made = self._db.execute(
            "INSERT INTO servers (key_hash, kind, address_hash, network_hash, user_hash, port, choices, created, seen)"
            " VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (key_hash, kind, address_hash, network_hash, user_hash, port, json.dumps(choices), now, now),
        )
        return made.lastrowid

    def update(self, server_id, **fields):
        assert fields and self._fields >= fields.keys()
        if "choices" in fields:
            fields["choices"] = json.dumps(fields["choices"])
        names = ", ".join(f"{name} = ?" for name in fields)
        self._db.execute(f"UPDATE servers SET {names} WHERE id = ?", (*fields.values(), server_id))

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
        """Servers that ended before `time` and empty starts go; who has had a demo stays, for good."""
        self._db.execute("DELETE FROM servers WHERE ended < ?", (time,))
        self._db.execute("DELETE FROM empty_starts WHERE at < ?", (time,))
