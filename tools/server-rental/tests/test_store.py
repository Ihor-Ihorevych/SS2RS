import tempfile
import unittest
from pathlib import Path

from rental.store import Store


class StoreTest(unittest.TestCase):
    def test_it_outlives_a_restart_and_forgets_all_but_the_demos(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "servers.sqlite"
            store = Store(path)
            made = [
                store.add(key_hash=k, kind="demo", address_hash="a", port=25610, choices={"level": "x"}, now=5.0)
                for k in ("one", "two")
            ]
            store.update(made[0], ended=10.0, why="time_over")
            store.use_demo("a", 6.0)
            store.add_empty_start("a", 7.0)
            store.close()

            store = Store(path)
            self.assertEqual([s.id for s in store.running()], [made[1]])
            self.assertEqual(store.by_key("one").why, "time_over")
            self.assertEqual(store.by_key("two").choices, {"level": "x"})
            self.assertEqual((store.empty_starts("a", 0), store.empty_starts("a", 7)), (1, 0))
            store.forget_before(11.0)
            self.assertIsNone(store.by_key("one"))
            self.assertIsNotNone(store.by_key("two"), "it still runs")
            self.assertEqual(store.empty_starts("a", 0), 0)
            self.assertTrue(store.demo_used("a"), "for good")
            store.free("a")
            self.assertFalse(store.demo_used("a"))
            store.close()
