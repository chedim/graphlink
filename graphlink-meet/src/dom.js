(function (op, arg) {
  // ============================================================================================
  // THE ONLY PLACE THAT KNOWS GOOGLE MEET'S PAGE.
  // Meet's DOM changes without notice. Every selector and phrase below is a GUESS of what Meet's
  // page looks like and was NOT verified against the live site (it cannot be reached from the
  // tests: they run against the fake meeting page in tests/common/fake.rs, which mimics these
  // guesses). Expect to fix this table on the first real run.
  // ============================================================================================
  var SEL = {
    nameInput: 'input[aria-label="Your name"]',
    micOn: 'button[aria-label^="Turn off microphone"]',
    micMuted: 'button[aria-label^="Turn on microphone"]',
    camOn: 'button[aria-label^="Turn off camera"]',
    leave: 'button[aria-label="Leave call"]',
    captionsOff: 'button[aria-label^="Turn on captions"]',
    chatButton: 'button[aria-label^="Chat with everyone"]',
    chatInput: 'textarea[aria-label="Send a message"]',
    caption: '[data-caption-block]', captionSpeaker: '[data-caption-speaker]', captionText: '[data-caption-text]',
    message: '[data-message-id]', messageFrom: '[data-sender-name]', messageText: '[data-message-text]',
    participant: '[data-participant-id]', participantName: '[data-participant-name]'
  };
  var TXT = {
    join: /^(join now|ask to join)$/i,
    continueWithout: /continue without (microphone|camera)/i,
    waiting: /asking to be let in|waiting for (the host|someone) to let you in|someone in the meeting will let you in/i,
    declined: /denied your request|can't join this (video )?call|someone in the call denied/i,
    ended: /you left the meeting|the meeting has ended|you've been removed from the meeting|you have been removed from the meeting/i,
    signin: /sign in to (join|continue)/i
  };
  // ============================================================================================

  function vis(el) {
    if (!el.getClientRects().length) return false;
    var s = getComputedStyle(el);
    return s.visibility !== 'hidden' && s.display !== 'none';
  }
  function clean(s) { return (s || '').replace(/\s+/g, ' ').trim(); }
  function qa(sel) { return Array.prototype.filter.call(document.querySelectorAll(sel), vis); }
  function q(sel) { return qa(sel)[0] || null; }
  function label(el) { return clean(el.getAttribute('aria-label')) || clean(el.innerText); }
  function button(re) { return Array.prototype.filter.call(document.querySelectorAll('button,[role=button]'), vis).find(function (b) { return re.test(label(b)); }) || null; }
  function click(el, what) {
    el.scrollIntoView({ block: 'center', inline: 'center' });
    var r = el.getBoundingClientRect();
    return { kind: 'click', what: what, x: r.left + r.width / 2, y: r.top + r.height / 2 };
  }
  function text(el, sel) { var e = el.querySelector(sel); return clean(e ? e.textContent : ''); }

  function state() {
    var body = document.body ? document.body.innerText : '';
    if (q(SEL.leave)) return 'joined';
    if (TXT.ended.test(body)) return 'ended';
    if (TXT.declined.test(body)) return 'declined';
    if (TXT.waiting.test(body)) return 'waiting';
    var ready = q(SEL.nameInput) || button(TXT.join) || button(TXT.continueWithout);
    if (location.hostname === 'accounts.google.com' || (TXT.signin.test(body) && !ready)) return 'signin';
    if (ready) return 'prejoin';
    return 'loading';
  }

  if (op === 'focus') {
    var el = q(arg === 'chat' ? SEL.chatInput : SEL.nameInput);
    if (!el) return JSON.stringify({ err: arg === 'chat' ? 'the chat is not open on the page (no message field)' : 'there is no name field on the page' });
    el.focus(); if (el.select) el.select();
    return JSON.stringify({ ok: true });
  }
  if (op === 'mic') {
    // arg: true = the microphone should be on. Meet's button is labelled with what a click does.
    var on = q(SEL.micOn), off = q(SEL.micMuted);
    if (!on && !off) return JSON.stringify({ err: 'the page has no microphone button' });
    if (!!on === !!arg) return JSON.stringify({ ok: true, already: true });
    return JSON.stringify(click(on || off, arg ? 'microphone on' : 'microphone off'));
  }
  if (op === 'leave') {
    var b = q(SEL.leave);
    if (!b) return JSON.stringify({ err: 'the page has no Leave button: the peer is not in the meeting' });
    return JSON.stringify(click(b, 'leave'));
  }

  // observe: what the page shows, and the one next step toward being joined with captions and chat on
  var st = state(), next = null, needName = false;
  if (st === 'prejoin' || st === 'waiting' || st === 'joined') {
    var ni = st === 'prejoin' ? q(SEL.nameInput) : null;
    if (ni && !ni.value && !arg.name) needName = true;
    if (ni && arg.name && ni.value !== arg.name) next = { kind: 'type', field: 'name', text: arg.name };
    var mic = q(SEL.micOn), cam = q(SEL.camOn);
    if (!next && mic && st !== 'joined') next = click(mic, 'microphone off');
    if (!next && cam) next = click(cam, 'camera off');
    if (!next && st === 'prejoin' && !needName) {
      var go = button(TXT.continueWithout) || button(TXT.join);
      if (go) next = click(go, 'join');
    }
    if (!next && st === 'joined') {
      var cc = q(SEL.captionsOff), chat = q(SEL.chatButton);
      if (cc) next = click(cc, 'captions on');
      else if (!q(SEL.chatInput) && chat) next = click(chat, 'chat open');
    }
  }
  var participants = [];
  qa(SEL.participant).forEach(function (p) { var n = text(p, SEL.participantName) || label(p); if (n && participants.indexOf(n) < 0) participants.push(n); });
  return JSON.stringify({
    state: st, muted: q(SEL.micOn) ? false : (q(SEL.micMuted) ? true : null), href: location.href, next: next, needName: needName, participants: participants,
    captions: qa(SEL.caption).map(function (c) { return [text(c, SEL.captionSpeaker), text(c, SEL.captionText)]; }),
    messages: qa(SEL.message).map(function (m) { return [text(m, SEL.messageFrom), text(m, SEL.messageText)]; })
  });
})
