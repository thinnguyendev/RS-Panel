// Runs inside a frame. Only this page may load the captcha provider's script
// (see captcha_csp in src/main.rs); the answer goes to the panel by message.
(function () {
  var q = new URLSearchParams(location.search);
  var hcaptcha = q.get('p') === 'hcaptcha';
  var dark = q.get('theme') === 'dark';
  var send = function (m) { m.source = 'rspanel-captcha'; parent.postMessage(m, location.origin); };
  // The frame must match the page's colour scheme or it gets an opaque backdrop.
  document.documentElement.style.colorScheme = dark ? 'dark' : 'light';
  window.captchaReady = function () {
    try {
      (hcaptcha ? window.hcaptcha : window.grecaptcha).render('box', {
        sitekey: q.get('k'),
        theme: dark ? 'dark' : 'light',
        callback: function (token) { send({ token: token }); },
        'expired-callback': function () { send({ token: '' }); },
        'error-callback': function () { send({ error: 'The captcha reported an error. Check the site key and the allowed domains.' }); },
      });
      send({ ready: true });
    } catch (e) { send({ error: 'The captcha could not start: ' + e.message }); }
  };
  var s = document.createElement('script');
  s.async = true;
  s.src = hcaptcha ? 'https://js.hcaptcha.com/1/api.js?onload=captchaReady&render=explicit' : 'https://www.google.com/recaptcha/api.js?onload=captchaReady&render=explicit';
  s.onerror = function () { send({ error: 'The captcha script could not be loaded. Check your connection or ad blocker.' }); };
  document.head.append(s);
})();
