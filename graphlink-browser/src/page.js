(function () {
  if (window.__glinstalled) return;
  window.__glinstalled = true;
  var pending = false;
  function changed() {
    if (pending) return;
    pending = true;
    setTimeout(function () { pending = false; if (window.glchanged) window.glchanged('changed'); }, 0);
  }
  new MutationObserver(changed).observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
  document.addEventListener('readystatechange', changed);
  window.addEventListener('load', changed);
  document.addEventListener('input', changed, true);
  document.addEventListener('change', changed, true);
})();
