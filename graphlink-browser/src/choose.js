(function (id, want) {
  var el = window.__gl.els.get(id).deref(), o = Array.prototype.find.call(el.options, function (o) { return o.text.trim() === want || o.value === want; });
  if (!o) return JSON.stringify({ err: 'the select has no option ' + JSON.stringify(want) + ' (its options: ' + Array.prototype.map.call(el.options, function (o) { return JSON.stringify(o.text.trim()); }).join(', ') + ')' });
  el.value = o.value; el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true }));
  return JSON.stringify({ ok: true });
})
