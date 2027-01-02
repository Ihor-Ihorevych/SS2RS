import time
import unittest
from unittest import mock

from rental.renting import HOUR, price
from rental.service import DAY, MINUTE
from tests import test_service
from tests.test_service import CHOICES

ANN, BEN = 11, 22


class RentingTest(unittest.TestCase):
    game, until, state, refused = (getattr(test_service.ServiceTest, n) for n in ("game", "until", "state", "refused"))
    demo, join, passes, heard = (getattr(test_service.ServiceTest, n) for n in ("demo", "join", "passes", "heard"))

    def setUp(self):
        self.links = []
        test_service.ServiceTest.setUp(self)

    def begin(self):
        test_service.ServiceTest.begin(self)
        self.config.rental = True
        self.service.invoice = self.invoice

    def invoice(self, payload, hours, stars, language, adds):
        self.links.append((payload, hours, stars, language, adds))
        return "https://t.me/$" + payload

    def order(self, address="1.2.3.4", hours=3):
        key = self.service.order_server(address, CHOICES, hours)
        return key, self.links[-1][0]

    def pay(self, payload, user=ANN, stars=45, charge=None):
        self.assertIsNone(self.service.may_pay(payload, user, stars))
        return self.service.paid(payload, user, charge or "charge " + payload, stars)

    def rented(self, address="1.2.3.4", hours=3, stars=45):
        key, payload = self.order(address, hours)
        self.assertEqual(self.pay(payload, stars=stars).state, "served")
        self.until(lambda: self.state(key) == "playing")
        return key

    def owed(self):
        return [(o.user, o.charge, o.stars) for o in self.service.refunds()]

    def restarted(self, after=0):
        self.service.close()
        self.time += after
        self.begin()
        self.service.resume()

    def test_the_prices_the_owner_confirmed(self):
        prices = self.config.prices
        self.assertEqual([price(prices, h) for h in (1, 2, 3, 6, 12, 24)], [15, 30, 45, 69, 117, 153])
        self.assertEqual(self.service.info("1.2.3.4")["rent"]["prices"][23], 153)

    def test_from_the_order_to_the_end(self):
        key, payload = self.order()
        self.assertEqual(self.links, [(payload, 3, 45, "en", False)])
        state = self.service.state(key)
        self.assertEqual((state["state"], state["stars"], state["link"], state["left"]), ("unpaid", 45, "https://t.me/$" + payload, 600))
        self.assertEqual(self.service.store.running(), [], "nothing runs before it is paid")
        self.pay(payload)
        self.until(lambda: self.state(key) == "playing")
        self.assertEqual(self.service.state(key)["left"], 3 * HOUR, "from when it can be joined, with nobody there")
        self.assertEqual(self.service.servers_of(ANN)[0]["name"], CHOICES.name)
        self.passes(3 * HOUR - 14 * MINUTE)
        self.assertIn("ends in 14 minutes", self.heard(key))
        self.passes(14 * MINUTE)
        self.assertEqual(self.service.state(key)["why"], "time_over")
        self.assertEqual(self.owed(), [])
        self.assertEqual(self.service.info("1.2.3.4")["demo"], "free", "a rental is no demo")

    def test_told_twice_it_starts_one_server(self):
        key, payload = self.order()
        first = self.pay(payload)
        again = self.service.paid(payload, ANN, "charge " + payload, 45)
        self.assertEqual(first.id, again.id)
        self.restarted()
        self.service.paid(payload, ANN, "charge " + payload, 45)
        self.assertEqual(len(self.service.store.running()), 1)
        self.assertEqual(self.owed(), [])

    def test_a_link_that_is_paid_twice_gives_the_second_payment_back(self):
        key, payload = self.order()
        self.pay(payload)
        self.assertEqual(self.service.may_pay(payload, BEN, 45), "order_over")
        self.service.paid(payload, BEN, "another", 45)
        self.assertEqual(self.owed(), [(BEN, "another", 45)])
        self.assertEqual(len(self.service.store.running()), 1)
        self.service.refunded(self.service.refunds()[0].id)
        self.assertEqual(self.owed(), [])
        self.service.paid(payload, BEN, "another", 45)
        self.assertEqual(self.owed(), [], "and not twice")

    def test_who_may_not_pay(self):
        key, payload = self.order()
        self.assertEqual(self.service.may_pay("unknown", ANN, 45), "no_such_order")
        self.assertEqual(self.service.may_pay(payload, ANN, 1), "no_such_order")
        self.assertIsNone(self.service.may_pay(payload, ANN, 45))
        self.assertIsNone(self.service.may_pay(payload, ANN, 45), "they went back and try again")
        self.assertEqual(self.service.may_pay(payload, BEN, 45), "order_over", "one at a time")
        self.service.pause(True)
        self.assertEqual(self.service.may_pay(payload, ANN, 45), "paused")
        self.service.pause(False)
        self.time += 11 * MINUTE
        self.assertEqual(self.service.may_pay(payload, ANN, 45), "order_over")
        self.service.tick()
        self.assertEqual(self.service.state(key)["why"], "not_paid")
        order = self.service.store.order_by_payload(payload)
        self.assertEqual((order.choices, order.user), ({}, None), "neither the password nor who nearly paid")

    def test_paid_too_late(self):
        key, payload = self.order()
        self.assertIsNone(self.service.may_pay(payload, ANN, 45))
        self.time += 11 * MINUTE
        self.service.paid(payload, ANN, "late", 45)
        self.assertEqual(self.owed(), [(ANN, "late", 45)])
        self.assertEqual(self.service.state(key)["why"], "refund")

    def test_a_place_is_held_while_somebody_pays(self):
        self.config.most = self.config.most_demos = 1
        key, payload = self.order()
        self.refused("full", self.service.start_demo, "5.5.5.5", CHOICES)
        self.refused("full", self.service.order_server, "5.5.5.5", CHOICES, 1)
        info = self.service.info("5.5.5.5")
        self.assertEqual((info["demo"], info["rent"]["state"], info["next_place"]), ("full", "full", 600))
        self.pay(payload)
        self.refused("full", self.service.start_demo, "5.5.5.5", CHOICES)
        self.assertEqual(len(self.service.store.running()), 1)

    def test_orders_nobody_pays(self):
        for _ in range(5):
            key, _ = self.order()
            self.refused("order_open", self.service.order_server, "1.2.3.4", CHOICES, 1)
            self.service.cancel(key)
            self.assertEqual(self.service.state(key)["why"], "not_paid")
        self.refused("too_many_orders", self.service.order_server, "1.2.3.4", CHOICES, 1)
        self.order("5.5.5.5")
        self.time += DAY + 1
        self.service.tick()
        self.order()

    def test_cancelled_and_paid_all_the_same(self):
        key, payload = self.order()
        self.assertIsNone(self.service.may_pay(payload, ANN, 45))
        self.service.cancel(key)
        self.service.tick()
        self.service.cancel(key)
        self.service.paid(payload, ANN, "c", 45)
        self.assertEqual(self.owed(), [(ANN, "c", 45)], "its place is given up")

    def test_cancelled_a_moment_too_late(self):
        key, payload = self.order()
        self.pay(payload)
        self.refused("paid_already", self.service.cancel, key)
        self.until(lambda: self.state(key) == "playing")
        self.refused("no_such_server", self.service.cancel, "nobody's")

    def test_the_machine_stood_still(self):
        key = self.rented()
        self.config.jump = 30
        with self.assertLogs("rental", "WARNING"):
            self.passes(9 * MINUTE)
        self.assertEqual(self.service.state(key)["left"], 3 * HOUR)
        with self.assertLogs("rental", "WARNING"):
            self.passes(3 * HOUR)
        self.assertEqual(self.service.state(key)["why"], "broke")
        self.assertEqual(len(self.owed()), 1)

    def test_one_that_hangs_goes_on(self):
        key = self.rented()
        game = self.game(key)
        game.order("deaf")
        self.config.silent = 0.3
        with self.assertLogs("rental", "WARNING"):
            self.until(lambda: self.game(key) is not game)
        self.config.silent = 60
        self.assertFalse(game.alive)
        self.until(lambda: self.state(key) == "playing")
        self.assertEqual(self.owed(), [])

    def test_hours_are_ordered_one_at_a_time(self):
        key = self.rented(hours=1, stars=15)
        self.service.order_hours(key, 23)
        first = self.links[-1][0]
        self.service.order_hours(key, 23)
        second = self.links[-1][0]
        self.assertEqual(self.service.may_pay(first, ANN, 150), "order_over")
        self.assertIsNone(self.service.may_pay(second, ANN, 150))
        self.refused("hours_open", self.service.order_hours, key, 1)
        self.service.paid(second, ANN, "c", 150)
        self.refused("too_many_hours", self.service.order_hours, key, 1)
        self.assertEqual(self.service.state(key)["left"], 24 * HOUR)

    def test_hours_that_are_none(self):
        for hours in (0, 25, -1, 1.5, "3", True, None, [3]):
            self.refused("bad_hours", self.service.order_server, "1.2.3.4", CHOICES, hours)

    def test_more_hours(self):
        key = self.rented(hours=1, stars=15)
        self.assertEqual(self.service.state(key)["hours_more"], 23)
        self.refused("too_many_hours", self.service.order_hours, key, 24)
        self.passes(50 * MINUTE)
        made = self.service.order_hours(key, 2, "ru")
        self.assertEqual(made["stars"], 30)
        self.assertEqual(self.links[-1][1:], (2, 30, "ru", True))
        self.pay(self.links[-1][0], BEN, 30)
        self.assertEqual(self.service.state(key)["left"], 2 * HOUR + 10 * MINUTE)
        self.passes(HOUR)
        self.assertEqual(self.state(key), "playing")
        self.assertEqual(self.service.servers_of(BEN), [], "a present")
        self.passes(70 * MINUTE)
        self.assertEqual(self.state(key), "ended")

    def test_more_hours_for_one_that_has_ended(self):
        key = self.rented(hours=1, stars=15)
        self.service.order_hours(key, 1)
        payload = self.links[-1][0]
        self.assertIsNone(self.service.may_pay(payload, ANN, 15))
        self.service.stop(key)
        self.service.paid(payload, ANN, "x", 15)
        self.assertEqual(self.owed(), [(ANN, "x", 15)])
        demo = self.demo("5.5.5.5")
        self.join(demo)
        self.until(lambda: self.state(demo) == "playing")
        self.refused("demo_no_hours", self.service.order_hours, demo, 1)

    def test_one_that_does_not_start(self):
        key, payload = self.order()
        with mock.patch.object(self.service, "_start_game", side_effect=OSError("no such file")), self.assertLogs("rental"):
            self.pay(payload)
        self.assertEqual(len(self.owed()), 1)
        self.assertEqual(self.service.state(key)["why"], "did_not_start")

    def test_a_crash_goes_on_and_the_third_pays_back(self):
        key = self.rented()
        self.join(key)
        for crash in range(3):
            self.time += 60
            self.passes(0)
            game = self.game(key)
            game.order("dies")
            while game.alive:
                time.sleep(0.01)
            self.time += 5
            with self.assertLogs("rental", "WARNING"):
                self.until(lambda: self.game(key) is not game)
            self.until(lambda: self.state(key) == "playing")
            self.assertEqual(self.service.state(key)["left"], 3 * HOUR - 60 * (crash + 1), "what was lost is given back")
            self.assertEqual(self.owed(), [])
        self.game(key).order("dies")
        self.until(lambda: self.state(key) == "ended")
        self.assertEqual(self.service.state(key)["why"], "broke")
        self.assertEqual(len(self.owed()), 1)

    def test_over_a_restart(self):
        key = self.rented()
        waiting, payload = self.order("5.5.5.5")
        self.restarted(5 * MINUTE)
        self.until(lambda: self.state(key) == "playing")
        self.assertEqual(self.service.state(key)["left"], 3 * HOUR)
        self.pay(payload)
        self.until(lambda: self.state(waiting) == "playing")
        self.restarted(11 * MINUTE)
        self.assertEqual({self.service.state(k)["why"] for k in (key, waiting)}, {"broke"})
        self.assertEqual(len(self.owed()), 2)
        self.restarted()
        self.assertEqual(len(self.owed()), 2, "still owed")

    def test_a_restart_between_the_payment_and_the_server(self):
        key, payload = self.order()
        with mock.patch.object(self.service, "_serve", side_effect=OSError("the power is gone")), self.assertRaises(OSError):
            self.pay(payload)
        self.restarted()
        self.until(lambda: self.state(key) == "playing")
        self.assertEqual(self.owed(), [])
        key, payload = self.order("5.5.5.5")
        with mock.patch.object(self.service, "_serve", side_effect=OSError("?")):
            with self.assertRaises(OSError):
                self.pay(payload)
            with self.assertLogs("rental", "ERROR"):
                self.service.tick()
        self.assertEqual(len(self.owed()), 1, "or the Stars go back")
        key, payload = self.order("6.6.6.6")
        with mock.patch.object(self.service, "_serve", side_effect=OSError("?")), self.assertRaises(OSError):
            self.pay(payload)
        self.restarted(HOUR)
        with self.assertLogs("rental", "WARNING"):
            self.service.tick()
        self.assertEqual(len(self.owed()), 3, "nobody waits for it any more, nor for the first one")

    def test_without_telegram(self):
        self.service.invoice = mock.Mock(side_effect=OSError("no line"))
        with self.assertLogs("rental", "WARNING"):
            self.refused("no_telegram", self.service.order_server, "1.2.3.4", CHOICES, 1)
        self.assertEqual(self.service.store.holding(self.time), [])
        self.assertEqual(self.service.store.unpaid(self.service._address("1.2.3.4")[1], 0), 0, "that was not their fault")
        self.service.invoice = None
        self.assertIsNone(self.service.info("1.2.3.4")["rent"])
        self.refused("no_renting", self.service.order_server, "1.2.3.4", CHOICES, 1)
        self.service.invoice, self.config.rental = self.invoice, False
        self.refused("no_renting", self.service.order_server, "1.2.3.4", CHOICES, 1)

    def test_the_owner_gives_stars_back(self):
        key = self.rented()
        number = self.service.last_orders()[0].id
        self.assertFalse(self.service.refund(number + 1))
        self.assertTrue(self.service.refund(number))
        self.assertFalse(self.service.refund(number))
        self.assertEqual(len(self.owed()), 1)
        self.assertEqual(self.state(key), "playing")

    def test_what_is_kept(self):
        key = self.rented()
        _, unpaid = self.order("5.5.5.5")
        self.service.stop(key)
        self.time += 31 * DAY
        self.service.tick()
        self.assertIsNone(self.service.store.order_by_payload(unpaid))
        order = self.service.last_orders()[0]
        self.assertEqual((order.user, order.stars, order.choices, order.network_hash, order.link, order.key_hash), (ANN, 45, {}, "", None, None))
        self.refused("no_such_server", self.service.state, key)
        self.assertTrue(self.service.refund(order.id))
