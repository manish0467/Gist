// Gist site: the Space demo, the live keyboard and copy buttons.
(function () {
  'use strict';

  var reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  var typing = function (el) {
    return el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName));
  };

  // ---------------------------------------------------------------- the gist
  var demo = document.querySelector('.demo');
  var trigger = demo.querySelector('.trigger');
  var marks = demo.querySelectorAll('mark');
  var points = demo.querySelectorAll('.points li');
  var demoVisible = false;

  Array.prototype.forEach.call(marks, function (m, i) { m.style.setProperty('--d', reduced ? 0 : i * 140); });
  Array.prototype.forEach.call(points, function (p, i) {
    p.style.setProperty('--d', reduced ? 0 : 700 + i * 260);
    p.tabIndex = 0;
    // Each point lights up the sentences it came from.
    var link = function (on) {
      Array.prototype.forEach.call(demo.querySelectorAll('mark[data-n="' + p.dataset.n + '"]'), function (m) {
        m.classList.toggle('focus', on);
      });
    };
    p.addEventListener('mouseenter', function () { link(true); });
    p.addEventListener('mouseleave', function () { link(false); });
    p.addEventListener('focus', function () { link(true); });
    p.addEventListener('blur', function () { link(false); });
  });

  function condense() {
    if (demo.dataset.state === 'done') return;
    trigger.classList.add('pressed');
    setTimeout(function () {
      demo.dataset.state = 'done';
      // After the reveal, highlighting from the points should respond at once.
      setTimeout(function () {
        Array.prototype.forEach.call(marks, function (m) { m.style.setProperty('--d', 0); });
        Array.prototype.forEach.call(points, function (p) { p.style.setProperty('--d', 0); });
      }, reduced ? 0 : 2000);
    }, reduced ? 0 : 140);
  }
  trigger.addEventListener('click', condense);

  if ('IntersectionObserver' in window) {
    new IntersectionObserver(function (entries) {
      demoVisible = entries[0].isIntersecting;
    }, { threshold: 0.45 }).observe(demo);
  }

  // ---------------------------------------------------------------- keyboard
  var ACTIONS = {
    j: 'Next message', k: 'Previous message', ' ': 'Get the gist of this email',
    r: 'Reply', a: 'Reply all', f: 'Forward, attachments included', d: 'Draft a reply with AI',
    c: 'Write a new email', e: 'Archive', '#': 'Delete', i: 'Move back to the inbox',
    s: 'Star or unstar', u: 'Mark read or unread', v: 'Switch between formatted and plain text',
    '/': 'Search', g: 'Go to a folder: then I, S, T, A or D', q: 'Quit'
  };
  var SHORT = {
    j: 'next', k: 'prev', r: 'reply', a: 'all', f: 'fwd', d: 'draft', c: 'new', e: 'archive',
    '#': 'delete', i: 'inbox', s: 'star', u: 'unread', v: 'plain', '/': 'search', g: 'go to', q: 'quit',
    ' ': 'get the gist'
  };
  var ROWS = [
    ['1', '2', ['3', '#'], '4', '5', '6', '7', '8', '9', '0'],
    ['q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p'],
    ['a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l', ';'],
    ['z', 'x', 'c', 'v', 'b', 'n', 'm', ',', '.', '/'],
    [' ']
  ];
  var keys = {};
  var readout = document.getElementById('readout');

  ROWS.forEach(function (row, r) {
    var holder = document.querySelector('.row[data-row="' + r + '"]');
    row.forEach(function (k) {
      var label = Array.isArray(k) ? k[1] : k;
      var shown = Array.isArray(k) ? k[0] + ' ' + k[1] : k.toUpperCase();
      var el = document.createElement('span');
      el.className = 'key' + (k === ' ' ? ' space' : '') + (ACTIONS[label] ? ' live' : '');
      el.innerHTML = '<span></span><small></small>';
      el.firstChild.textContent = k === ' ' ? 'Space' : shown;
      el.lastChild.textContent = SHORT[label] || '';
      if (ACTIONS[label]) el.addEventListener('pointerdown', function () { press(label); });
      keys[label] = el;
      holder.appendChild(el);
    });
  });

  function press(k) {
    var el = keys[k];
    if (!el) return;
    el.classList.add('down');
    setTimeout(function () { el.classList.remove('down'); }, 160);
    if (!ACTIONS[k]) return;
    readout.innerHTML = '<kbd></kbd><span></span>';
    readout.firstChild.textContent = k === ' ' ? 'Space' : k.toUpperCase();
    readout.lastChild.textContent = ACTIONS[k];
  }

  document.addEventListener('keydown', function (ev) {
    if (ev.ctrlKey || ev.metaKey || ev.altKey || typing(document.activeElement)) return;
    var k = ev.key.length === 1 ? ev.key.toLowerCase() : '';
    if (k === ' ' && demoVisible && demo.dataset.state !== 'done' && document.activeElement !== trigger) {
      ev.preventDefault(); // Space would scroll; here it condenses the email, like in the app.
      condense();
    }
    press(k);
  });

  // ---------------------------------------------------------------- copy
  Array.prototype.forEach.call(document.querySelectorAll('.copy'), function (button) {
    button.addEventListener('click', function () {
      var text = document.getElementById(button.dataset.copy).textContent;
      navigator.clipboard.writeText(text).then(function () {
        button.textContent = 'Copied';
        setTimeout(function () { button.textContent = 'Copy'; }, 1600);
      }, function () {
        button.textContent = 'Select and copy';
      });
    });
  });
})();
