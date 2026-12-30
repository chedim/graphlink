(function (kind, arg) {
  var g = window.__gl;
  function find(id) { var r = g && g.els.get(id); var el = r && r.deref(); return el && el.isConnected ? el : null; }
  if (kind === 'scroll' && (arg === 'top' || arg === 'bottom')) {
    window.scrollTo(0, arg === 'top' ? 0 : Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0));
    return JSON.stringify({ ok: true });
  }
  var el = find(arg);
  if (!el) return JSON.stringify({ err: 'element ' + arg + ' is not on the page (read elements again: ids last as long as the page\'s load)' });
  if (kind === 'scroll') { el.scrollIntoView({ block: 'center', inline: 'center' }); return JSON.stringify({ ok: true }); }
  el.scrollIntoView({ block: 'center', inline: 'center' });
  var r = el.getBoundingClientRect();
  if (kind === 'click') {
    if (el.disabled) return JSON.stringify({ err: 'element ' + arg + ' is not clickable: it is disabled' });
    if (!r.width || !r.height) return JSON.stringify({ err: 'element ' + arg + ' is not clickable: it has no size on the page' });
    var x = r.left + r.width / 2, y = r.top + r.height / 2, top = document.elementFromPoint(x, y);
    if (!top || !(top === el || el.contains(top) || top.contains(el))) return JSON.stringify({ err: 'element ' + arg + ' is not clickable: another element covers it' });
    return JSON.stringify({ ok: true, x: x, y: y });
  }
  if (kind === 'focus') {
    var t = el.tagName;
    if (t === 'SELECT') return JSON.stringify({ ok: true, select: true });
    var typeable = t === 'TEXTAREA' || el.isContentEditable || (t === 'INPUT' && !/^(checkbox|radio|button|submit|reset|image|file|range|color)$/i.test(el.type));
    if (!typeable || el.disabled || el.readOnly) return JSON.stringify({ err: 'element ' + arg + ' is not a text field you can type in' });
    el.focus();
    if (el.select) el.select();
    return JSON.stringify({ ok: true });
  }
  return JSON.stringify({ err: 'unknown act' });
})
