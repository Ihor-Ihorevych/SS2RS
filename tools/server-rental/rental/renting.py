"""Paid hours: an order holds a place, Telegram says that it is paid, and only then there is a server. Nothing here talks to Telegram itself."""

import logging
import secrets
import shutil

from .choices import Refused

log = logging.getLogger("rental")

MINUTE, HOUR, DAY = 60, 60 * 60, 24 * 60 * 60

# What becomes of an order:
#   open -> asked (Telegram wants to take the Stars, and we said yes) -> paid (written down) -> served (the server is there)
#   open or asked -> over (nobody paid); paid or served -> refund (the Stars have to go back) -> refunded


def price(prices, hours):
    """In Stars. `prices` are pairs: up to this hour, each hour costs so much."""
    return sum(next(each for upto, each in prices if hour <= upto) for hour in range(1, hours + 1))


class Renting:
    """The part of the `Service` that is about money. `invoice` makes a link to pay by, and is the bot's."""

    invoice = None

    def can_rent(self):
        return self.config.rental and self.invoice is not None

    def _hours(self, hours):
        if type(hours) is not int or not 1 <= hours <= self.config.most_hours:
            raise Refused("bad_hours")
        return hours

    def _rent_refusal(self, network_hash, running):
        """Why nobody at this address can order a server now, or None."""
        if self.store.is_on("paused"):
            return "paused"
        if self.store.holding(self._now(), network_hash):
            return "order_open"
        if self.store.unpaid(network_hash, self._now() - DAY) >= self.config.unpaid_orders:
            return "too_many_orders"
        return "full" if self._no_room(running) else None

    def _link(self, order_id, language, adds):
        """Asks Telegram for the link to pay by: not with the lock, since that takes a while."""
        order = self.store.order(order_id)
        try:
            link = self.invoice(order.payload, order.hours, order.stars, language, adds)
        except Exception as error:
            log.warning("order %d: no link to pay by: %s", order_id, error)
            with self._lock:
                self.store.update_order(order_id, state="over", choices={})
            raise Refused("no_telegram") from None
        with self._lock:
            self.store.update_order(order_id, link=link)
        return link

    def order_server(self, address, choices, hours, language="en"):
        """Holds a place for somebody at `address`. Returns the key of the panel, where the link to pay by is."""
        hours = self._hours(hours)
        _, network_hash = self._address(address)
        with self._lock:
            if not self.can_rent():
                raise Refused("no_renting")
            if why := self._rent_refusal(network_hash, self.store.running()):
                raise Refused(why)
            key = secrets.token_urlsafe(16)
            order_id = self.store.add_order(
                payload=secrets.token_urlsafe(16),
                key_hash=self._hash("key " + key),
                network_hash=network_hash,
                choices=choices.stored(),
                hours=hours,
                stars=price(self.config.prices, hours),
                made=self._now(),
                until=self._now() + self.config.hold,
            )
        self._link(order_id, language, False)
        return key

    def order_hours(self, key, hours, language="en"):
        """More hours for a server that runs. Returns the link to pay by, and the Stars."""
        hours = self._hours(hours)
        with self._lock:
            if not self.can_rent():
                raise Refused("no_renting")
            server, _ = self._my_game(key)
            if why := self._hours_refusal(server, hours):
                raise Refused(why)
            for other in self.store.open_orders_of(server.id, self._now()):
                if other.state == "asked":
                    raise Refused("hours_open")
                self.store.update_order(other.id, until=self._now())  # the new one takes its place
            stars = price(self.config.prices, hours)
            order_id = self.store.add_order(
                payload=secrets.token_urlsafe(16),
                server_id=server.id,
                network_hash=server.network_hash,
                choices={},
                hours=hours,
                stars=stars,
                made=self._now(),
                until=self._now() + self.config.hold,
            )
        return {"link": self._link(order_id, language, True), "stars": stars}

    def _hours_refusal(self, server, hours):
        if not server or server.ended or not server.ends:
            return "ended"
        if server.kind != "rental":
            return "demo_no_hours"
        return "too_many_hours" if hours > self._hours_more(server) else None

    def _hours_more(self, server):
        """How many hours can be added, so that it ends at most a day from now."""
        if server.kind != "rental" or not server.ends or server.ended or not self.can_rent():
            return 0
        # A minute less counts as an hour: who rents a day can add one hour after 59 minutes, not after 60.
        return max(0, int((self.config.most_hours * HOUR - (server.ends - self._now()) + MINUTE) // HOUR))

    # What Telegram says

    def may_pay(self, payload, user, stars):
        """Just before somebody pays: why not, or None. After a yes the place is held for them once more as long."""
        with self._lock:
            order = self.store.order_by_payload(payload)
            if not order or order.stars != stars:
                return "no_such_order"
            if order.state not in ("open", "asked") or order.until <= self._now() or (order.state == "asked" and order.user != user):
                return "order_over"
            if not self.can_rent() or self.store.is_on("paused"):
                return "paused"
            if order.server_id:
                others = [o for o in self.store.open_orders_of(order.server_id, self._now()) if o.id != order.id]
                why = "hours_open" if others else self._hours_refusal(self.store.by_id(order.server_id), order.hours)
            else:
                why = "full" if self._no_room(self.store.running(), order.id) else None
            if not why:
                self.store.update_order(order.id, state="asked", user=user, until=self._now() + self.config.hold)
            return why

    def paid(self, payload, user, charge, stars):
        """Somebody has paid. Returns the order; told twice about the same payment, it does nothing the second time."""
        with self._lock:
            if known := self.store.order_by_charge(charge):
                return known
            order = self.store.order_by_payload(payload)
            if not order or order.charge or order.stars != stars:
                # A link that was paid twice, or one from before the state was lost.
                order_id = self.store.add_order(
                    payload=secrets.token_urlsafe(16), network_hash="", choices={}, hours=0, stars=stars, made=self._now(),
                    until=self._now(), state="refund", user=user, charge=charge, paid=self._now(),
                )
                log.warning("order %d: paid for nothing we have, the Stars go back", order_id)
                return self.store.order(order_id)
            held = order.state in ("open", "asked") and order.until > self._now()
            # From here on it is written down, whatever happens.
            self.store.update_order(order.id, state="paid", user=user, charge=charge, paid=self._now(), until=self._now() if held else 0)
            log.info("order %d: paid, %d Stars", order.id, stars)
            self._serve(self.store.order(order.id))
            return self.store.order(order.id)

    def _serve(self, order):
        """Gives what was paid for, or marks the Stars to go back."""
        if order.server_id:
            server = self.store.by_id(order.server_id)
            # Not asking once more whether it is too many hours: that was before the payment.
            if not server or server.ended or not server.ends:
                return self.store.update_order(order.id, state="refund")
            with self.store.together():
                self.store.update(server.id, ends=server.ends + order.hours * HOUR, warned=0)
                self.store.update_order(order.id, state="served")
            log.info("server %d: %d hours more", server.id, order.hours)
            return None
        port = self._free_port(self.store.running())
        if port is None or not order.until:
            log.warning("order %d: paid when its place was not held any more, the Stars go back", order.id)
            return self.store.update_order(order.id, state="refund", choices={})
        with self.store.together():
            server_id = self.store.add(
                key_hash=order.key_hash,
                kind="rental",
                address_hash="",
                network_hash=order.network_hash,
                user_hash=self._user(order.user),
                port=port,
                choices=order.choices,
                hours=order.hours,
                now=self._now(),
            )
            self.store.update_order(order.id, state="served", server_id=server_id, choices={})
        server = self.store.by_id(server_id)
        shutil.rmtree(self._home(server), ignore_errors=True)
        log.info("server %d: rented for %d hours on port %d, %s", server_id, order.hours, port, order.choices["level"])
        self._launch(server)
        return None

    def _tick_orders(self):
        for order in self.store.orders("paid"):
            if self._now() - order.paid > self.config.broken:
                log.warning("order %d: nothing could be done for it in time, the Stars go back", order.id)
                self.store.update_order(order.id, state="refund", choices={})
                continue
            try:
                self._serve(order)  # the service ended between the two
            except Exception:
                log.exception("order %d: cannot be served, the Stars go back", order.id)
                self.store.update_order(order.id, state="refund", choices={})
        self.store.end_orders(self._now())

    # Stars that go back

    def refunds(self):
        """The orders whose Stars have to go back."""
        with self._lock:
            return self.store.orders("refund")

    def refunded(self, order_id):
        with self._lock:
            self.store.update_order(order_id, state="refunded")
            log.info("order %d: the Stars went back", order_id)

    def refund(self, order_id):
        """The machine's owner gives the Stars of an order back. Its server goes on."""
        with self._lock:
            order = self.store.order(order_id)
            if not order or order.state != "served":
                return False
            self.store.update_order(order_id, state="refund")
            return True

    def last_orders(self, most=10):
        with self._lock:
            return self.store.last_orders(most)

    # The panel before there is a server

    def _order_state(self, key):
        """What the panel shows for an order without a server, or None."""
        order = self.store.order_by_key(self._hash("key " + key)) if isinstance(key, str) and key else None
        if not order or order.state == "served":  # its server is forgotten by now
            return None
        out = {"kind": "rental", "name": order.choices.get("name", ""), "level": "", "players": [], "left": None, "stars": order.stars, "hours": order.hours}
        if order.state in ("open", "asked") and order.until > self._now():
            return out | {"state": "unpaid", "link": order.link, "left": int(order.until - self._now())}
        if order.state == "paid":
            return out | {"state": "starting"}
        return out | {"state": "ended", "why": "refund" if order.state in ("refund", "refunded") else "not_paid"}

    def cancel(self, key):
        """Gives the place of an unpaid order up. One that is paid by now is not touched: that is what `stop` is for."""
        with self._lock:
            order = self.store.order_by_key(self._hash("key " + key)) if isinstance(key, str) and key else None
            if not order:
                raise Refused("no_such_server")
            if order.state in ("open", "asked"):
                # If the Stars are on their way after all, they go back.
                self.store.update_order(order.id, until=self._now())
            elif order.state != "over":
                raise Refused("paid_already")
