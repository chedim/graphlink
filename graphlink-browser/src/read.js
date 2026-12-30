(function () {
  var g = window.__gl || (window.__gl = { n: 0, ids: new WeakMap(), els: new Map() });
  var sel = 'a[href],button,input:not([type=hidden]),select,textarea,summary,[role=button],[role=link],[role=checkbox],[role=textbox],[contenteditable=""],[contenteditable=true],[onclick]';
  function visible(el) {
    if (!el.getClientRects().length) return false;
    var s = getComputedStyle(el);
    return s.visibility !== 'hidden' && s.display !== 'none';
  }
  function clean(s) { return (s || '').replace(/\s+/g, ' ').trim(); }
  function role(el) {
    var r = el.getAttribute('role'); if (r) return r;
    var t = el.tagName.toLowerCase();
    if (t === 'a') return 'link';
    if (t === 'button' || t === 'summary') return 'button';
    if (t === 'select') return 'select';
    if (t === 'textarea') return 'textbox';
    if (t === 'input') {
      var ty = (el.getAttribute('type') || 'text').toLowerCase();
      if (ty === 'checkbox' || ty === 'radio') return ty;
      if (ty === 'button' || ty === 'submit' || ty === 'reset' || ty === 'image') return 'button';
      return 'textbox';
    }
    return el.isContentEditable ? 'textbox' : 'button';
  }
  function label(el, r) {
    var a = clean(el.getAttribute('aria-label')); if (a) return a;
    if (el.labels && el.labels.length) { var l = clean(el.labels[0].innerText); if (l) return l; }
    if (r === 'textbox' || r === 'select') return clean(el.getAttribute('placeholder')) || clean(el.getAttribute('name')) || clean(el.getAttribute('title'));
    var t = clean(el.innerText); if (t) return t;
    return clean(el.getAttribute('value')) || clean(el.getAttribute('title')) || clean(el.getAttribute('alt')) || clean(el.getAttribute('name'));
  }
  var out = [];
  document.querySelectorAll(sel).forEach(function (el) {
    if (!visible(el)) return;
    var id = g.ids.get(el);
    if (id === undefined) { id = ++g.n; g.ids.set(el, id); g.els.set(id, new WeakRef(el)); }
    var r = role(el), e = { id: id, role: r, text: label(el, r) };
    if (el.tagName === 'A' && el.href) e.href = el.href;
    if (r === 'checkbox' || r === 'radio') e.value = el.checked ? 'checked' : 'unchecked';
    else if ('value' in el && el.value !== '' && el.tagName !== 'BUTTON') e.value = el.value;
    out.push(e);
  });
  return JSON.stringify({ ready: document.readyState, title: document.title, url: location.href, text: document.body ? document.body.innerText.replace(/[ \t]*\n\s*/g, '\n').trim() : '', elements: out });
})()
