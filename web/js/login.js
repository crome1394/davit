// The sign-in page.

import { api } from './api.js';
import { h, add, clear, button } from './dom.js';

export function showLogin(root, done) {
  document.title = 'Sign in · Davit';
  const user = h('input', { class: 'input', name: 'username', autocomplete: 'username', autocapitalize: 'none', spellcheck: false, required: true });
  const pass = h('input', { class: 'input', name: 'password', type: 'password', autocomplete: 'current-password', required: true });
  const code = h('input', { class: 'input', name: 'code', inputMode: 'numeric', autocomplete: 'one-time-code', placeholder: '123456' });
  const codeField = h('label', { class: 'field', hidden: true }, h('span', {}, 'Code from your authenticator app'), code,
    h('span', { class: 'hint' }, 'Lost the app? Enter one of your recovery codes.'));
  const error = h('p', { class: 'form-error', role: 'alert', hidden: true });
  const submit = button('Sign in', null, { kind: 'primary', type: 'submit' });
  const form = h('form', {
    class: 'login-card',
    onsubmit: async (ev) => {
      ev.preventDefault();
      submit.disabled = true;
      error.hidden = true;
      try {
        await api('POST', '/login', { username: user.value, password: pass.value, code: code.value });
        done();
      } catch (e) {
        if (e.data.needCode && codeField.hidden) {
          codeField.hidden = false;
          code.focus();
        } else {
          error.textContent = e.message;
          error.hidden = false;
          if (e.data.needCode) { code.value = ''; code.focus(); }
        }
      } finally {
        submit.disabled = false;
      }
    },
  },
  h('img', { src: '/favicon.svg', alt: '', class: 'login-logo' }),
  h('h1', {}, 'Davit'),
  h('p', { class: 'hint' }, 'Sign in to your contacts.'),
  h('label', { class: 'field' }, h('span', {}, 'User name'), user),
  h('label', { class: 'field' }, h('span', {}, 'Password'), pass),
  codeField, error, submit);
  add(clear(root), h('div', { class: 'login' }, form));
  user.focus();
}
