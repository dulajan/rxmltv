'use strict';
// The rxmltv web UI: a single page, no libraries. It talks to the JSON API of the same server (/api/...).
(() => {
  const TX = {
    en: {
      now: 'Now', guide: 'Guide', favorites: 'Favorites', search: 'Search', filter: 'Filter channels', refine: 'more, narrow the filter',
      next: 'Next', nothing: 'Nothing is on.', noStars: 'Tap the star next to a channel in the Guide to see here what is on now.',
      noFavs: 'No favorites yet. Open a programme and tap the heart.', noGuide: 'The guide has not been generated yet.',
      searchHint: 'Search programme titles', noResults: 'Nothing found.', addFav: 'Add to favorites', removeFav: 'Remove from favorites',
      readonly: 'Set a web password to change favorites.', premiere: 'NEW', rerun: 'RERUN', download: 'XMLTV file',
      selectChannel: 'Choose a channel.', selectProgramme: 'Choose a programme.', star: 'Show in Now', unstar: 'Remove from Now',
      error: 'Something went wrong', loading: 'Loading…', upcoming: 'No upcoming airing in the guide.', back: 'Back',
      c_director: 'Director', c_actor: 'Actors', c_presenter: 'Presenter', c_writer: 'Writer', c_producer: 'Producer', c_composer: 'Composer',
    },
    cs: {
      now: 'Teď', guide: 'Program', favorites: 'Oblíbené', search: 'Hledat', filter: 'Filtrovat stanice', refine: 'dalších, zúžte filtr',
      next: 'Potom', nothing: 'Nic neběží.', noStars: 'Klepněte v Programu na hvězdičku u stanice a tady uvidíte, co právě běží.',
      noFavs: 'Zatím žádné oblíbené. Otevřete pořad a klepněte na srdce.', noGuide: 'Program zatím nebyl vytvořen.',
      searchHint: 'Hledat v názvech pořadů', noResults: 'Nic nenalezeno.', addFav: 'Přidat do oblíbených', removeFav: 'Odebrat z oblíbených',
      readonly: 'Pro změnu oblíbených nastavte heslo webu.', premiere: 'NOVÉ', rerun: 'REPRÍZA', download: 'Soubor XMLTV',
      selectChannel: 'Vyberte stanici.', selectProgramme: 'Vyberte pořad.', star: 'Zobrazit v Teď', unstar: 'Odebrat z Teď',
      error: 'Něco se nepovedlo', loading: 'Načítá se…', upcoming: 'V programu není žádné další vysílání.', back: 'Zpět',
      c_director: 'Režie', c_actor: 'Hrají', c_presenter: 'Moderuje', c_writer: 'Scénář', c_producer: 'Producent', c_composer: 'Hudba',
    },
    sk: {
      now: 'Teraz', guide: 'Program', favorites: 'Obľúbené', search: 'Hľadať', filter: 'Filtrovať stanice', refine: 'ďalších, zúžte filter',
      next: 'Potom', nothing: 'Nič nebeží.', noStars: 'Klepnite v Programe na hviezdičku pri stanici a tu uvidíte, čo práve beží.',
      noFavs: 'Zatiaľ žiadne obľúbené. Otvorte reláciu a klepnite na srdce.', noGuide: 'Program zatiaľ nebol vytvorený.',
      searchHint: 'Hľadať v názvoch relácií', noResults: 'Nič sa nenašlo.', addFav: 'Pridať do obľúbených', removeFav: 'Odstrániť z obľúbených',
      readonly: 'Na zmenu obľúbených nastavte heslo webu.', premiere: 'NOVÉ', rerun: 'REPRÍZA', download: 'Súbor XMLTV',
      selectChannel: 'Vyberte stanicu.', selectProgramme: 'Vyberte reláciu.', star: 'Zobraziť v Teraz', unstar: 'Odstrániť z Teraz',
      error: 'Niečo sa nepodarilo', loading: 'Načítava sa…', upcoming: 'V programe nie je žiadne ďalšie vysielanie.', back: 'Späť',
      c_director: 'Réžia', c_actor: 'Hrajú', c_presenter: 'Moderuje', c_writer: 'Scenár', c_producer: 'Producent', c_composer: 'Hudba',
    },
  };
  let lang = 'en';
  const t = (key) => (TX[lang] && TX[lang][key]) || TX.en[key] || key;

  const $ = (selector, root = document) => root.querySelector(selector);

  function el(tag, attrs, ...kids) {
    const node = document.createElement(tag);
    for (const [key, value] of Object.entries(attrs || {})) {
      if (value === false || value == null) continue;
      if (key === 'class') node.className = value;
      else if (key.startsWith('on')) node.addEventListener(key.slice(2), value);
      else node.setAttribute(key, value === true ? '' : value);
    }
    for (const kid of kids.flat()) {
      if (kid == null || kid === false) continue;
      node.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
    }
    return node;
  }

  const norm = (text) => text.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();

  async function api(path, options) {
    const response = await fetch(path, options);
    const body = await response.json().catch(() => ({}));
    if (!response.ok) {
      const error = new Error(body.error || String(response.status));
      error.status = response.status;
      throw error;
    }
    return body;
  }

  // ----- state -----
  const store = {
    get(key, fallback) { try { return JSON.parse(localStorage.getItem(key)) ?? fallback; } catch { return fallback; } },
    set(key, value) { try { localStorage.setItem(key, JSON.stringify(value)); } catch { /* private mode */ } },
  };
  const S = {
    info: null,
    channels: [],
    byIdx: new Map(),
    idxOf: new Map(),
    stars: new Set(store.get('rxmltv.stars', [])),
    filter: '',
    token: 0,
    timer: null,
    guide: null,
    lastGuide: null,
  };

  const fmtDay = (iso) =>
    new Intl.DateTimeFormat(lang, { weekday: 'short', day: 'numeric', month: 'numeric', timeZone: 'UTC' }).format(new Date(iso + 'T12:00:00Z'));
  const range = (p) => (p.e ? `${p.h}–${p.e}` : p.h);
  const logoImg = (src) => el('img', { class: 'logo' + (src ? '' : ' none'), src: src || 'data:,', alt: '', loading: 'lazy' });
  const nowSecs = () => Date.now() / 1000;

  function route() {
    let parts;
    try { parts = location.hash.replace(/^#\/?/, '').split('/').map(decodeURIComponent); } catch { parts = []; }
    return { view: parts[0] || 'now', a: parts[1], b: parts[2], c: parts[3] };
  }

  // ----- the frame -----
  const VIEWS = ['now', 'guide', 'favorites', 'search'];
  function renderTabs(active) {
    $('#tabs').replaceChildren(
      ...VIEWS.map((view) => el('a', { href: view === 'guide' && S.lastGuide ? S.lastGuide : '#/' + view, class: view === active ? 'on' : null }, t(view))),
    );
  }

  async function boot() {
    S.info = await api('/api/info');
    lang = TX[S.info.lang] ? S.info.lang : 'en';
    document.documentElement.lang = lang;
    const list = await api('/api/channels');
    S.channels = list.c.map(([i, id, name, cc, logo]) => ({ i, id, name, cc, logo, key: norm(`${name} ${id} ${cc}`) }));
    S.byIdx = new Map(S.channels.map((c) => [c.i, c]));
    S.idxOf = new Map(S.channels.map((c) => [c.id, c.i]));
    const link = $('#download');
    link.textContent = t('download');
    link.href = '/' + encodeURIComponent(S.info.file);
    link.hidden = false;
    $('#back').setAttribute('aria-label', t('back'));
  }

  function showMessage(text) {
    $('#view').replaceChildren(el('div', { class: 'msg' }, text));
  }

  async function render() {
    const mine = ++S.token;
    clearInterval(S.timer);
    S.timer = null;
    const r = route();
    try {
      if (!S.info) await boot();
      if (mine !== S.token) return;
      renderTabs(r.view);
      $('#back').hidden = !(r.view === 'guide' && r.a != null);
      if (r.view === 'guide') {
        S.lastGuide = location.hash;
        await guideView(r, mine);
      } else if (r.view === 'favorites') {
        await favoritesView(mine);
      } else if (r.view === 'search') {
        searchView(r.a || '');
      } else {
        await nowView(mine);
        S.timer = setInterval(render, 60000);
      }
    } catch (error) {
      if (mine === S.token) showMessage(error.status === 503 ? t('noGuide') : `${t('error')} (${error.message})`);
    }
  }

  // ----- stars (the channels shown in Now) -----
  function toggleStar(channel, button) {
    if (S.stars.has(channel.id)) S.stars.delete(channel.id); else S.stars.add(channel.id);
    store.set('rxmltv.stars', [...S.stars]);
    button.classList.toggle('on', S.stars.has(channel.id));
    button.textContent = S.stars.has(channel.id) ? '★' : '☆';
    button.title = S.stars.has(channel.id) ? t('unstar') : t('star');
  }

  function starButton(channel) {
    const on = S.stars.has(channel.id);
    const button = el('button', { class: 'star' + (on ? ' on' : ''), type: 'button', title: on ? t('unstar') : t('star') }, on ? '★' : '☆');
    button.addEventListener('click', (event) => { event.preventDefault(); event.stopPropagation(); toggleStar(channel, button); });
    return button;
  }

  // ----- Now -----
  async function nowView(mine) {
    const indexes = [...S.stars].map((id) => S.idxOf.get(id)).filter((i) => i != null);
    if (!indexes.length) {
      showMessage(t('noStars'));
      return;
    }
    const data = await api('/api/now?ch=' + indexes.join(','));
    if (mine !== S.token) return;
    const now = nowSecs();
    const rows = data.n.map((entry) => {
      const current = entry.now;
      const meter = el('div', { class: 'meter' }, el('i'));
      if (current) meter.firstChild.style.width = Math.max(0, Math.min(100, ((now - current.s) / (current.z - current.s)) * 100)) + '%';
      const target = current ? `#/guide/${entry.ch}/${current.d}/${current.i}` : `#/guide/${entry.ch}`;
      return el('a', { class: 'row', href: target },
        logoImg(entry.l),
        el('div', { class: 'grow' },
          el('div', { class: 'ellip' }, el('strong', {}, entry.cn), ' ', current ? current.t : t('nothing')),
          current ? meter : null,
          el('div', { class: 'muted small ellip' }, `${t('next')}: ${entry.next ? `${entry.next.h} ${entry.next.t}` : '—'}`)),
        el('span', { class: 'time' }, current ? range(current) : ''));
    });
    $('#view').replaceChildren(el('div', { class: 'page' }, el('div', { class: 'card' }, rows)));
  }

  // ----- Guide: channels, programmes of a day, details -----
  function ensureGuide() {
    if (S.guide) return S.guide;
    const channels = el('section', { class: 'pane', id: 'channels' });
    const programmes = el('section', { class: 'pane', id: 'programmes' });
    const details = el('section', { class: 'pane', id: 'details' });
    const root = el('div', { class: 'guide', 'data-pane': 'channels' }, channels, programmes, details);
    const filter = el('input', { type: 'search', placeholder: t('filter'), autocomplete: 'off', 'aria-label': t('filter') });
    const list = el('div');
    filter.addEventListener('input', () => { S.filter = filter.value; fillChannels(); });
    channels.append(el('div', { class: 'sticky' }, filter), list);
    S.guide = { root, channels, programmes, details, list, selected: null, loaded: null, lang };
    fillChannels();
    return S.guide;
  }

  function fillChannels() {
    const g = S.guide;
    const query = norm(S.filter || '');
    const rows = [];
    let total = 0;
    for (const channel of S.channels) {
      if (query && !channel.key.includes(query)) continue;
      total += 1;
      if (rows.length < 300) {
        rows.push(el('a', { class: 'row', href: `#/guide/${channel.i}`, 'data-ch': channel.i },
          logoImg(channel.logo), el('span', { class: 'grow ellip' }, channel.name), starButton(channel)));
      }
    }
    if (total > rows.length) rows.push(el('div', { class: 'empty small' }, `+${total - rows.length} ${t('refine')}`));
    g.list.replaceChildren(...rows);
    markChannel(g.selected);
  }

  function markChannel(ch) {
    const g = S.guide;
    g.selected = ch;
    for (const row of g.list.querySelectorAll('.row.sel')) row.classList.remove('sel');
    if (ch != null) $(`.row[data-ch="${ch}"]`, g.list)?.classList.add('sel');
  }

  async function guideView(r, mine) {
    const g = ensureGuide();
    if ($('#view').firstChild !== g.root) $('#view').replaceChildren(g.root);
    const ch = r.a != null ? Number(r.a) : null;
    const p = r.c != null ? Number(r.c) : null;
    g.root.setAttribute('data-pane', p != null ? 'details' : ch != null ? 'programmes' : 'channels');
    markChannel(ch);

    if (ch == null) {
      g.programmes.replaceChildren(el('div', { class: 'empty' }, t('selectChannel')));
      g.details.replaceChildren(el('div', { class: 'empty' }, t('selectProgramme')));
      g.loaded = null;
      return;
    }
    const days = S.info.days;
    const date = r.b || (days.includes(S.info.today) ? S.info.today : days[0]);
    await fillProgrammes(g, ch, date, p, mine);
    if (mine !== S.token) return;
    if (p != null) await fillDetails(g, ch, date, p, mine);
    else g.details.replaceChildren(el('div', { class: 'empty' }, t('selectProgramme')));
  }

  async function fillProgrammes(g, ch, date, p, mine) {
    const channel = S.byIdx.get(ch);
    if (!channel) {
      g.programmes.replaceChildren(el('div', { class: 'empty' }, t('selectChannel')));
      return;
    }
    const key = `${ch}|${date}`;
    if (g.loaded !== key) {
      const data = await api(`/api/day?ch=${ch}&date=${encodeURIComponent(date)}`);
      if (mine !== S.token) return;
      const now = nowSecs();
      const head = el('div', { class: 'sticky' },
        el('h2', {}, logoImg(channel.logo), channel.name),
        el('div', { class: 'days' }, S.info.days.map((day) => el('a', { href: `#/guide/${ch}/${day}`, class: day === date ? 'on' : null }, fmtDay(day)))));
      const rows = data.p.length
        ? data.p.map((pr) => {
            const classes = ['row', 'prog'];
            if (pr.s <= now && now < pr.z) classes.push('now');
            if (pr.z <= now) classes.push('past');
            return el('a', { class: classes.join(' '), href: `#/guide/${ch}/${date}/${pr.i}`, 'data-p': pr.i },
              el('span', { class: 'time' }, pr.h),
              el('div', { class: 'grow' }, el('div', { class: 'title ellip' }, pr.t), pr.st ? el('div', { class: 'muted small ellip' }, pr.st) : null),
              pr.q ? el('span', { class: 'tag' }, pr.q) : null,
              pr.n ? el('span', { class: 'tag' }, t('premiere')) : null,
              pr.r ? el('span', { class: 'tag' }, t('rerun')) : null,
              pr.f ? el('span', { class: 'dot' }, '●') : null);
          })
        : [el('div', { class: 'empty' }, t('nothing'))];
      g.programmes.replaceChildren(head, ...rows);
      g.loaded = key;
      // a fresh day: scroll so that what is on now (and what follows) is in view
      const current = $('.row.now', g.programmes);
      if (current) g.programmes.scrollTop = Math.max(0, current.offsetTop - head.offsetHeight - 70);
      else g.programmes.scrollTop = 0;
    }
    for (const row of g.programmes.querySelectorAll('.row.sel')) row.classList.remove('sel');
    if (p != null) {
      const row = $(`.row[data-p="${p}"]`, g.programmes);
      row?.classList.add('sel');
      row?.scrollIntoView({ block: 'nearest' });
    }
  }

  async function fillDetails(g, ch, date, p, mine) {
    const d = await api(`/api/programme?ch=${ch}&p=${p}`);
    if (mine !== S.token) return;

    const tags = [d.quality, d.n ? t('premiere') : null, d.r ? t('rerun') : null].filter(Boolean).map((tag) => el('span', { class: 'tag' }, tag));
    const info = [d.cats.join(', '), d.year, d.country, d.length, d.rating ? `${d.rating}` : null].filter(Boolean).join(' · ');

    const kinds = {};
    for (const [kind, name] of d.credits) (kinds[kind] ||= []).push(name);
    const order = ['director', 'actor', 'presenter', 'writer', 'producer', 'composer'];
    const credits = [...order, ...Object.keys(kinds).filter((k) => !order.includes(k))]
      .filter((kind) => kinds[kind])
      .flatMap((kind) => [el('dt', {}, TX[lang]['c_' + kind] || kind.charAt(0).toUpperCase() + kind.slice(1)), el('dd', {}, kinds[kind].join(', '))]);

    const favorite = el('button', { class: 'button', type: 'button', disabled: S.info.readonly, title: S.info.readonly ? t('readonly') : null });
    const showFavorite = () => {
      favorite.classList.toggle('on', !!d.f);
      favorite.textContent = (d.f ? '♥ ' : '♡ ') + t(d.f ? 'removeFav' : 'addFav');
    };
    showFavorite();
    favorite.addEventListener('click', async () => {
      try {
        const r = await api('/api/favorite', { method: 'POST', headers: { 'Content-Type': 'application/x-www-form-urlencoded' }, body: 'title=' + encodeURIComponent(d.t) });
        d.f = r.favorite ? 1 : 0;
        showFavorite();
        g.loaded = null; // the dots in the list
        await fillProgrammes(g, ch, date, p, S.token);
      } catch (error) {
        favorite.title = error.message;
      }
    });

    const channel = S.byIdx.get(ch);
    g.details.replaceChildren(el('div', { class: 'details' },
      d.picture ? el('img', { class: 'poster', src: d.picture, alt: '' }) : null,
      el('h1', {}, d.t),
      d.st ? el('div', { class: 'muted' }, d.st) : null,
      el('div', {}, el('strong', {}, `${fmtDay(d.d)} ${range(d)}`), d.episode ? ` · ${d.episode}` : ''),
      el('div', { class: 'muted small' }, d.cn),
      tags.length ? el('div', { class: 'chips' }, tags) : null,
      info ? el('div', { class: 'muted small' }, info) : null,
      d.desc ? d.desc.split(/\n+/).map((paragraph) => el('p', {}, paragraph)) : null,
      credits.length ? el('dl', {}, credits) : null,
      el('div', { class: 'chips' }, favorite, channel ? starLabelButton(channel) : null)));
  }

  function starLabelButton(channel) {
    const button = el('button', { class: 'button', type: 'button' });
    const show = () => { button.textContent = (S.stars.has(channel.id) ? '★ ' : '☆ ') + t(S.stars.has(channel.id) ? 'unstar' : 'star'); };
    show();
    button.addEventListener('click', () => {
      if (S.stars.has(channel.id)) S.stars.delete(channel.id); else S.stars.add(channel.id);
      store.set('rxmltv.stars', [...S.stars]);
      show();
      fillChannels();
    });
    return button;
  }

  // ----- Favorites -----
  const airingRow = (a) =>
    el('a', { class: 'row', href: `#/guide/${a.ch}/${a.d}/${a.i}` },
      el('span', { class: 'time' }, a.h),
      el('div', { class: 'grow' }, el('div', { class: 'ellip' }, a.t), el('div', { class: 'muted small ellip' }, `${fmtDay(a.d)} · ${a.cn}`)));

  async function favoritesView(mine) {
    const data = await api('/api/favorites');
    if (mine !== S.token) return;
    if (!data.f.length) {
      showMessage(t('noFavs'));
      return;
    }
    const cards = data.f.map((fav) => {
      const remove = S.info.readonly ? null : el('button', { class: 'star', type: 'button', title: t('removeFav') }, '✕');
      remove?.addEventListener('click', async () => {
        await api('/api/favorite', { method: 'POST', headers: { 'Content-Type': 'application/x-www-form-urlencoded' }, body: 'title=' + encodeURIComponent(fav.t) });
        render();
      });
      return el('div', { class: 'card' }, el('h3', {}, el('span', {}, '♥ ' + fav.t), remove),
        fav.a.length ? fav.a.map(airingRow) : el('div', { class: 'empty small' }, t('upcoming')));
    });
    $('#view').replaceChildren(el('div', { class: 'page' }, cards));
  }

  // ----- Search -----
  function searchView(initial) {
    const input = el('input', { class: 'search', type: 'search', placeholder: t('searchHint'), autocomplete: 'off', 'aria-label': t('searchHint') });
    const results = el('div');
    input.value = initial;
    $('#view').replaceChildren(el('div', { class: 'page' }, input, results));
    let waiting = null;
    let latest = 0;
    const run = async () => {
      const query = input.value.trim();
      const mine = ++latest;
      history.replaceState(null, '', '#/search/' + encodeURIComponent(query));
      if (!query) { results.replaceChildren(); return; }
      try {
        const data = await api('/api/search?q=' + encodeURIComponent(query));
        if (mine !== latest) return;
        results.replaceChildren(data.r.length ? el('div', { class: 'card' }, data.r.map(airingRow)) : el('div', { class: 'msg' }, t('noResults')));
      } catch (error) {
        results.replaceChildren(el('div', { class: 'msg' }, `${t('error')} (${error.message})`));
      }
    };
    input.addEventListener('input', () => { clearTimeout(waiting); waiting = setTimeout(run, 300); });
    if (initial) run(); else input.focus();
  }

  // ----- start -----
  $('#back').addEventListener('click', () => {
    const r = route();
    if (r.view !== 'guide') return;
    location.hash = r.c != null ? `#/guide/${r.a}/${r.b || ''}`.replace(/\/$/, '') : '#/guide';
  });
  window.addEventListener('hashchange', render);
  showMessage(t('loading'));
  render();
})();
