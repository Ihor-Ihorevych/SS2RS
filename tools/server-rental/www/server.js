"use strict";
// The words; English is also in the page itself. Whatever players or the server say is shown as text, never as HTML.
// Russian has three forms: 1 звезда (or звезду), 2 звезды, 5 звезд.
const stars = (n, one) => { const tens = n % 100, ones = n % 10; return tens > 10 && tens < 15 || ones === 0 || ones > 4 ? "звезд" : ones === 1 ? one : "звезды"; };
const WORDS = {
  en: {
    title: "A co-op server of your own", lead: "It runs on our machine, so nobody has to host. Your friends join from a PC or a phone.",
    new: "New server", level: "Level", password: "Password", name: "Name of the server", players: "Players at most", difficulty: "Difficulty", lives: "Lives",
    password_note: "4 to 32 letters or digits. Your friends type it. Do not use one you need elsewhere.",
    endless: "No limit", friendly_fire: "Players can hurt each other", address: "Address", copy: "Copy", copied: "Copied",
    how: "In the game: Multiplayer, Specify Server. Type the address, then the password.",
    playing_now: "Playing now", nobody: "Nobody has joined yet.", change: "Change level", restart: "Restart chapter", stop: "Stop the server",
    link_note: "Keep the link of this page: whoever has it controls the server.", again: "Back to the form",
    own_copy: "You and your friends need your own copies of Serious Sam 2, and SS2RS 0.1.9 or newer. This page gives out no game files.",
    privacy: "To give each address one demo we keep a scrambled code of your IP address, not the address. The rest about a server is deleted 30 days after it ends. The game's traffic is not encrypted.",
    free: "SS2RS is free forever.", free_how: "You never have to pay to play it, alone or in co-op, and every new version is free too. Hosting from the game's menu and running a server of your own cost nothing. Renting is for those who cannot host or do not want to: you pay for a place on our machine, not for the engine.",
    free_link: "How to host it yourself",
    fan: "SS2RS is a fan project. It is not affiliated with Croteam or Devolver Digital.",
    tourist: "Tourist", easy: "Easy", normal: "Normal", hard: "Hard", serious: "Serious",
    hours: "Hours", rent_note: "You pay with Telegram Stars. The time begins when the server can be joined. If it does not start, the Stars come back by themselves. Of a payment we keep your Telegram number, the number of the payment, the amount, the hours and the time.",
    cancel: "Cancel the order", add: "Add hours", unpaid: "left to pay", pay_how: "The button opens Telegram. The server starts by itself as soon as the Stars have arrived; keep this page open. If Telegram cannot sell you Stars there, buy them first in its Settings, under My Stars.",
    price: (h, s) => `${h} h: ${s} Stars`, rent: (s) => `Rent for ${s} Stars`, pay: (s) => `Pay ${s} Stars in Telegram`,
    other_ask: "This browser also controls another server of yours that still runs. Save the link of its page first, or you can no longer control it. Go on?",
    start: (m) => `Start a free demo, ${m} minutes`,
    about: (m) => `The ${m} minutes begin when the first player joins. One demo for each internet connection.`,
    kick: "Kick", kick_long: "Kick for 10 minutes", kick_ask: (n) => `Keep ${n} out for 10 minutes? Nobody new from the same home or phone network gets in meanwhile.`,
    stop_ask: "Stop the server for everybody?", away: "connection lost", loading: "A level is loading.",
    starting: "The server is starting. This takes up to a minute.", waiting: "left for the first player to join", playing: "left", ended: "This server has ended.",
    why: { time_over: "Its time is over.", stopped: "It was stopped.", nobody_came: "Nobody joined in time, so your demo is not used up.", did_not_start: "It did not start. Your demo is not used up, try again.", broke: "It broke down. That was our fault.", stopped_by_owner: "We had to stop it.", not_paid: "It was not paid in time. Nothing was taken.", refund: "There was no place for it any more. The Stars come back to you by themselves." },
    back: "The Stars for it come back to you by themselves.",
    errors: {
      order_open: "An order from this internet connection is waiting to be paid. Its page is open where it was made; it ends by itself after 10 minutes.", too_many_orders: "Too many orders from here were not paid today. Try again tomorrow.",
      hours_open: "Somebody is paying for more hours of this server right now. Try again in ten minutes.", paid_already: "It is paid: the server starts.",
      no_telegram: "Telegram did not answer. Try again in a minute.", too_many_hours: "A server can be paid for 24 hours ahead, not more.",
      demo_used: "There was a demo from this internet connection already. On a mobile network it may have been somebody else's.", demo_running: "A demo from this internet connection is running. Its panel is open where it was started.",
      too_many_starts: "Three servers were started from here today and nobody joined them. Try again tomorrow.", full: "All places are taken.",
      did_not_start: "The server did not start. Try again in a minute.", player_gone: "This player is not there any more.", ended: "This server has ended.", starting: "The server is not ready yet.",
      no_such_server: "This link leads to no server. It may have ended long ago.", paused: "No new servers at the moment. Try again later.",
      old_ticket: "The link from Telegram is too old. Ask the bot for a new one, or start the server without Telegram.", too_fast: "Too many requests. Wait a minute.", offline: "No connection to the server. Trying again.",
      bad_name: "The name needs 1 to 32 ordinary characters and cannot begin with a dash.", bad_password: "The password needs 4 to 32 English letters or digits.", other: "That did not work. Try again.",
    },
    next: (m) => `The next one may be free in ${m} min.`, ask_group: "Ask in the Telegram group", code: (c) => `If it was not yours, tell us this code: ${c}.`,
    ticket_note: "The server will also be listed in the Telegram account this link was made for. If somebody else sent you the link, they will control the server too.",
  },
  ru: {
    title: "Свой сервер для кооператива", lead: "Он работает на нашей машине, поэтому никому не нужно быть хостом. Друзья подключаются с компьютера или телефона.",
    new: "Новый сервер", level: "Уровень", password: "Пароль", name: "Название сервера", players: "Игроков, не больше", difficulty: "Сложность", lives: "Жизни",
    password_note: "От 4 до 32 латинских букв или цифр. Его вводят ваши друзья. Не берите пароль, который нужен вам где-то еще.",
    endless: "Без ограничения", friendly_fire: "Игроки могут ранить друг друга", address: "Адрес", copy: "Скопировать", copied: "Скопировано",
    how: "В игре: «Сетевая игра», «Указать сервер». Введите адрес, затем пароль.",
    playing_now: "Сейчас играют", nobody: "Пока никто не подключился.", change: "Сменить уровень", restart: "Начать главу заново", stop: "Остановить сервер",
    link_note: "Сохраните ссылку на эту страницу: у кого она есть, тот управляет сервером.", again: "Вернуться к форме",
    own_copy: "Вам и вашим друзьям нужны свои копии Serious Sam 2 и SS2RS 0.1.9 или новее. Файлов игры здесь нет.",
    privacy: "Чтобы давать по одной пробной игре на адрес, мы храним зашифрованный отпечаток вашего IP-адреса, а не сам адрес. Остальное о сервере удаляется через 30 дней после его конца. Данные игры передаются без шифрования.",
    free: "SS2RS бесплатен, и так будет всегда.", free_how: "За игру никогда не нужно платить, ни в одиночку, ни в кооперативе, и новые версии тоже бесплатны. Создать игру из меню или запустить собственный сервер можно даром. Аренда нужна тем, кто не может или не хочет быть хостом: вы платите за место на нашей машине, а не за движок.",
    free_link: "Как создать игру самому (на английском)",
    fan: "SS2RS – проект поклонников игры. Он не связан с Croteam и Devolver Digital.",
    tourist: "Турист", easy: "Легко", normal: "Нормально", hard: "Сложно", serious: "Серьезно",
    hours: "Часы", rent_note: "Оплата звездами Telegram. Время начинается, когда к серверу можно подключиться. Если он не запустится, звезды вернутся сами. О платеже мы храним ваш номер в Telegram, номер платежа, сумму, число часов и время.",
    cancel: "Отменить заказ", add: "Добавить часы", unpaid: "осталось на оплату", pay_how: "Кнопка откроет Telegram. Сервер запустится сам, как только придут звезды; не закрывайте эту страницу. Если там Telegram не может продать вам звезды, сначала купите их в его настройках, в разделе «Мои звезды».",
    price: (h, s) => `${h} ч: ${s} ${stars(s, "звезда")}`, rent: (s) => `Арендовать за ${s} ${stars(s, "звезду")}`, pay: (s) => `Оплатить ${s} ${stars(s, "звезду")} в Telegram`,
    other_ask: "Этот браузер управляет еще одним вашим сервером, и он работает. Сначала сохраните ссылку на его страницу, иначе управлять им больше не получится. Продолжить?",
    start: (m) => `Запустить бесплатно на ${m} минут`,
    about: (m) => `${m} минут начинаются, когда подключится первый игрок. Одна пробная игра на одно подключение к интернету.`,
    kick: "Выгнать", kick_long: "Выгнать на 10 минут", kick_ask: (n) => `Не пускать игрока ${n} 10 минут? За это время не войдет никто новый из той же домашней или мобильной сети.`,
    stop_ask: "Остановить сервер для всех?", away: "связь потеряна", loading: "Уровень загружается.",
    starting: "Сервер запускается. Это занимает до минуты.", waiting: "осталось, чтобы подключился первый игрок", playing: "осталось", ended: "Этот сервер закончил работу.",
    why: { time_over: "Его время вышло.", stopped: "Его остановили.", nobody_came: "Никто не подключился вовремя, поэтому пробная игра не потрачена.", did_not_start: "Он не запустился. Пробная игра не потрачена, попробуйте еще раз.", broke: "Он сломался. Это наша вина.", stopped_by_owner: "Нам пришлось его остановить.", not_paid: "Его не оплатили вовремя. Ничего не списано.", refund: "Места для него уже не было. Звезды вернутся к вам сами." },
    back: "Звезды за него вернутся к вам сами.",
    errors: {
      order_open: "Заказ с этого подключения ждет оплаты. Его страница открыта там, где его сделали; через 10 минут он закончится сам.", too_many_orders: "Сегодня отсюда слишком много неоплаченных заказов. Попробуйте завтра.",
      hours_open: "Кто-то прямо сейчас оплачивает часы для этого сервера. Попробуйте через десять минут.", paid_already: "Заказ уже оплачен: сервер запускается.",
      no_telegram: "Telegram не ответил. Попробуйте через минуту.", too_many_hours: "Сервер можно оплатить не больше чем на 24 часа вперед.",
      demo_used: "С этого подключения к интернету уже была пробная игра. В мобильной сети это мог быть кто-то другой.", demo_running: "Пробная игра с этого подключения уже идет. Ее страница открыта там, где ее запустили.",
      too_many_starts: "Сегодня отсюда запустили три сервера, и никто к ним не подключился. Попробуйте завтра.", full: "Все места заняты.",
      did_not_start: "Сервер не запустился. Попробуйте через минуту.", player_gone: "Этого игрока там уже нет.", ended: "Этот сервер закончил работу.", starting: "Сервер еще не готов.",
      no_such_server: "По этой ссылке нет сервера. Возможно, он давно закончил работу.", paused: "Сейчас новые серверы не запускаются. Попробуйте позже.",
      old_ticket: "Ссылка из Telegram устарела. Попросите у бота новую или запустите сервер без Telegram.", too_fast: "Слишком много запросов. Подождите минуту.", offline: "Нет связи с сервером. Пробуем снова.",
      bad_name: "Название: от 1 до 32 обычных символов, и не с дефиса.", bad_password: "Пароль: от 4 до 32 латинских букв или цифр.", other: "Не получилось. Попробуйте еще раз.",
    },
    next: (m) => `Следующее, возможно, освободится через ${m} мин.`, ask_group: "Спросить в группе в Telegram", code: (c) => `Если играли не вы, назовите нам этот код: ${c}.`,
    ticket_note: "Сервер появится и в том аккаунте Telegram, для которого сделана ссылка. Если ссылку вам прислал кто-то другой, он тоже сможет управлять сервером.",
  },
};
const $ = (id) => document.getElementById(id);
const place = location.pathname === "/server/" ? "" : location.pathname;
const memory = {
  // By its place too: a copy of the service for tests has a page of its own on the same site.
  get: (name) => { try { return localStorage.getItem(place + name); } catch { return null; } },
  set: (name, value) => { try { value === null ? localStorage.removeItem(place + name) : localStorage.setItem(place + name, value); } catch { /* private window */ } },
};
let language = memory.get("language") || ((navigator.language || "").toLowerCase().startsWith("ru") ? "ru" : "en");
let T = WORDS[language] || WORDS.en;
let info = null, state = null, key = "", ticket = "", more = null, fromMemory = false, trouble = null, ends = 0, timer = 0;

async function ask(path, body, as = key) {
  const headers = as ? { Authorization: `Bearer ${as}` } : {};
  const how = { headers, cache: "no-store" };
  if (body) { how.method = "POST"; how.body = JSON.stringify(body); headers["Content-Type"] = "application/json"; }
  let answer, data;
  try { answer = await fetch("api/" + path, how); data = await answer.json(); } catch { throw new Error("offline"); }
  if (!answer.ok) throw new Error(data.error || "other");
  return data;
}

function options(select, all, first) {
  const chosen = select.value || first;
  select.replaceChildren(...all.map(([value, text]) => new Option(text, value)));
  if (all.some(([value]) => value === chosen)) select.value = chosen;
}

function show(id, on) { $(id).hidden = !on; }

function clock(seconds) {
  const two = (n) => String(n).padStart(2, "0");
  const hours = Math.floor(seconds / 3600), rest = `${two(Math.floor(seconds / 60) % 60)}:${two(seconds % 60)}`;
  return hours ? `${hours}:${rest}` : rest;
}

function drawTrouble() {
  const box = $("trouble");
  show("trouble", trouble);
  if (!trouble) return box.replaceChildren();
  const text = [T.errors[trouble] || T.errors.other];
  if (trouble === "full" && info && info.next_place !== null) text.push(T.next(Math.max(1, Math.ceil(info.next_place / 60))));
  if (trouble === "demo_used" && info && info.code) text.push(T.code(info.code));
  const said = text.join(" ");
  if (box.firstChild && box.firstChild.data === said) return;
  box.replaceChildren(said);
  if (trouble === "demo_used" && info && /^https:\/\//.test(info.help)) {
    const link = document.createElement("a");
    link.href = info.help; link.textContent = T.ask_group;
    box.append(" ", link);
  }
}

function drawPlayers() {
  const now = JSON.stringify([state.players, language]);
  if ($("players").dataset.shown === now) return;  // nobody loses the button under the finger
  $("players").dataset.shown = now;
  $("players").replaceChildren(...state.players.map((p) => {
    const row = document.createElement("li"), name = document.createElement("span");
    name.textContent = p.away ? `${p.name} (${T.away})` : p.name;
    row.append(name);
    for (const long of [false, true]) {
      const button = document.createElement("button");
      button.type = "button"; button.textContent = long ? T.kick_long : T.kick;
      button.setAttribute("aria-label", `${button.textContent}: ${p.name}`);
      button.onclick = () => (!long || confirm(T.kick_ask(p.name))) && order(button, "kick", { seat: p.seat, name: p.name, for_a_while: long });
      row.append(button);
    }
    return row;
  }));
  show("nobody", !state.players.length);
}

function drawClock() {
  if (!state) return;
  const left = state.left === null ? null : Math.max(0, Math.round((ends - Date.now()) / 1000));
  $("clock").textContent = left === null ? "" : clock(left);
  let why = T.why[state.why] || "";
  // The same two ends mean something else to who has paid.
  if (state.kind === "rental" && ["did_not_start", "broke"].includes(state.why)) why = `${state.why === "broke" ? why + " " : ""}${T.back}`;
  $("clock-note").textContent = state.state === "ended" ? `${T.ended} ${why}` : T[state.state];
}

// A link that leads to Telegram and nowhere else, whatever the answer says.
function drawPay(id, link, stars) {
  const good = /^https:\/\/t\.me\//.test(link || "");
  show(id, good);
  if (good) { $(id).href = link; $(id).textContent = T.pay(stars); }
}

function drawRent() {
  const rent = info && info.rent;
  for (const id of ["hours-box", "rent", "rent-note"]) show(id, rent);
  if (!rent) return;
  const prices = rent.prices.map((stars, n) => [String(n + 1), T.price(n + 1, stars)]);
  options($("new").elements.hours, prices, "3");
  $("rent").textContent = T.rent(rent.prices[$("new").elements.hours.value - 1]);
  $("rent").disabled = rent.state !== "free";
}

function draw() {
  document.documentElement.lang = language;
  document.title = `${T.title}: SS2RS`;
  for (const at of document.querySelectorAll("[data-t]")) at.textContent = T[at.dataset.t];
  $("language").textContent = language === "ru" ? "English" : "Русский";
  $("language").lang = language === "ru" ? "en" : "ru";
  show("new", info && !key);
  show("ticket-note", ticket);
  show("panel", key && state);
  if (info) {
    options($("new").elements.level, info.levels); options($("level"), info.levels);
    options($("new").elements.players, Array.from({ length: info.most_players }, (_, n) => [String(n + 1), String(n + 1)]), String(info.most_players));
    options($("new").elements.difficulty, info.difficulties.map((d) => [d, T[d]]), "normal");
    $("start").textContent = T.start(info.minutes);
    $("start").disabled = info.demo !== "free";
    $("about").textContent = T.about(info.minutes);
    drawRent();
  }
  drawTrouble();
  if (!state) return;
  const over = state.state === "ended", ready = state.state === "waiting" || state.state === "playing", unpaid = state.state === "unpaid";
  $("panel-name").textContent = state.name;
  $("address").textContent = state.address || ""; $("password").textContent = state.password || "";
  show("way-in", !over && !unpaid); show("unpaid", unpaid); drawPay("pay", unpaid && state.link, state.stars); show("how", ready); show("link-note", !over); show("again", over); show("controls", ready);
  for (const id of ["change", "restart"]) $(id).disabled = !state.level;
  const most = state.hours_more || 0;
  show("add-box", most && info && info.rent); show("more-note", more); drawPay("pay-more", more && more.link, more && more.stars);
  if (most && info && info.rent) options($("more"), info.rent.prices.slice(0, most).map((stars, n) => [String(n + 1), T.price(n + 1, stars)]), "1");
  drawPlayers(); drawClock();
}

async function look() {
  clearTimeout(timer);
  try {
    if (key) {
      const before = state && state.level;
      const asked = key, now = await ask("server");
      if (asked !== key) return;
      if (more && now.left > (ends - Date.now()) / 1000 + 1800) more = null;  // the hours have arrived
      state = now;
      ends = Date.now() + (state.left || 0) * 1000;
      // Only a server that is there is worth remembering: a wrong link must not take the place of a good one.
      if (state.state !== "ended") memory.set("server", key); else if (memory.get("server") === key) memory.set("server", null);
      if (state.level && state.level !== before) $("level").value = state.level;
    } else {
      info = await ask("info");
      const mine = memory.get("server");
      if (mine && info.demo === "demo_running") return open(mine);  // it is this browser's own
    }
    if (!info) { info = await ask("info"); draw(); $("level").value = state.level || $("level").value; }
    if (trouble === "offline" || !key) trouble = !key && info.demo !== "free" ? info.demo : null;
  } catch (error) {
    trouble = error.message;
    if (trouble === "no_such_server") {
      // An old link: back to the form, and say why.
      if (memory.get("server") === key) memory.set("server", null);
      if (fromMemory) trouble = null;  // they followed no link, and the server is long gone
      key = ""; state = null;
      history.replaceState(null, "", location.pathname);
      try { info = await ask("info"); } catch { trouble = "offline"; }
    }
  }
  draw();
  const over = state && state.state === "ended";
  if (!over) timer = setTimeout(look, document.hidden ? 20000 : key ? 3000 : 15000);
}

async function order(button, what, body) {
  button.disabled = true;
  try { await ask(`server/${what}`, body); trouble = null; } catch (error) { trouble = error.message; }
  button.disabled = false;
  drawTrouble();
  clearTimeout(timer);
  timer = setTimeout(look, 400);
}

function follow(hash) {
  if (!hash.startsWith("t=")) return open(hash);
  // From the bot. What the browser remembers of an earlier server stays as it is.
  ticket = hash.slice(2); key = ""; state = null; trouble = null;
  history.replaceState(null, "", location.pathname);
  look();
}

function open(next) {
  key = next; state = null; trouble = null; more = null; fromMemory = false;
  history.replaceState(null, "", key ? `#${key}` : location.pathname);
  look();
}

// Whether nothing is lost when this browser remembers a new server in place of the old one.
async function free() {
  const mine = memory.get("server");
  if (!mine) return true;
  try { if ((await ask("server", null, mine)).state === "ended") return true; } catch (error) { return error.message === "no_such_server" || confirm(T.other_ask); }
  return confirm(T.other_ask);
}

$("new").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = $("new").elements, rent = event.submitter === $("rent"), button = rent ? $("rent") : $("start");
  button.disabled = true;
  try {
    if (!await free()) { button.disabled = false; return; }
    const made = await ask(rent ? "rent" : "demo", {
      level: form.level.value, name: form.name.value, password: form.password.value, players: Number(form.players.value),
      difficulty: form.difficulty.value, friendly_fire: form.friendly_fire.checked, lives: Number(form.lives.value),
      ...(rent ? { hours: Number(form.hours.value), language } : ticket && { ticket }),
    });
    open(made.key);
    scrollTo(0, 0);
  } catch (error) {
    trouble = error.message;
    if (trouble === "old_ticket") { ticket = ""; show("ticket-note", false); }
    button.disabled = false;
    drawTrouble();
    $("trouble").scrollIntoView({ block: "center" });
  }
});
$("language").onclick = () => { language = language === "ru" ? "en" : "ru"; T = WORDS[language]; memory.set("language", language); draw(); };
$("change").onclick = () => order($("change"), "level", { level: $("level").value });
$("restart").onclick = () => order($("restart"), "restart", {});
$("stop").onclick = () => confirm(T.stop_ask) && order($("stop"), "stop", {});
$("again").firstElementChild.onclick = () => open("");
$("cancel").onclick = () => order($("cancel"), "cancel", {});
$("new").elements.hours.onchange = drawRent;
$("add").onclick = async () => {
  $("add").disabled = true;
  try { more = await ask("server/hours", { hours: Number($("more").value), language }); trouble = null; } catch (error) { trouble = error.message; }
  $("add").disabled = false;
  draw();
};
for (const button of document.querySelectorAll("[data-copy]")) {
  button.onclick = async () => {
    try { await navigator.clipboard.writeText($(button.dataset.copy).textContent); button.textContent = T.copied; } catch { getSelection().selectAllChildren($(button.dataset.copy)); }
    setTimeout(() => { button.textContent = T.copy; }, 1500);
  };
}
addEventListener("hashchange", () => location.hash.slice(1) !== key && follow(location.hash.slice(1)));
document.addEventListener("visibilitychange", () => document.hidden || look());
setInterval(drawClock, 1000);

const arrivedWithout = !location.hash.slice(1);
const form = $("new").elements;
form.name.value = "Co-op";
form.password.value = Array.from(crypto.getRandomValues(new Uint8Array(6)), (n) => "abcdefghijkmnpqrstuvwxyz23456789"[n % 32]).join("");
draw();
follow(location.hash.slice(1) || memory.get("server") || "");
fromMemory = arrivedWithout;
