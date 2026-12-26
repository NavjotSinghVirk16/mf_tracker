import test from 'node:test';
import assert from 'node:assert/strict';

globalThis.localStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
globalThis.sessionStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };

const { state, isReadOnlyView, apiFetch } = await import('../static/js/api.js');
const { renderMultiSelectOptions, renderSingleSelectOptions } = await import('../static/js/multi-select.js');
const { setButtonBusy, showBoxSpinner } = await import('../static/js/ui-spinner.js');
const { showAppToast } = await import('../static/js/toast.js');

test('apiFetch: attaches Bearer token, X-Portfolio-Owner header, and triggers logout on 401', async () => {
    state.token = 'tok_abc';
    state.user.user_id = 'navjot';
    state.viewingOwner = 'alice';
    assert.equal(isReadOnlyView(), true);

    let capturedHeaders = null;
    globalThis.fetch = async (_url, opts) => {
        capturedHeaders = opts.headers;
        return { ok: true, status: 200 };
    };
    await apiFetch('/api/dashboard');
    assert.equal(capturedHeaders['Authorization'], 'Bearer tok_abc');
    assert.equal(capturedHeaders['X-Portfolio-Owner'], 'alice');

    let loggedOut = false;
    globalThis.window = { logout: () => { loggedOut = true; } };
    globalThis.fetch = async () => ({ ok: false, status: 401 });
    await assert.rejects(() => apiFetch('/api/dashboard'), /Session expired/);
    assert.equal(loggedOut, true);
});

test('multi-select: renders single & multi selection labels and clear button', () => {
    const dom = new Map([
        ['list', { innerHTML: '' }],
        ['lbl', { textContent: '' }],
    ]);
    globalThis.document = { getElementById: (id) => dom.get(id) || null };

    const opts = [
        { value: 'I1', label: 'Parag Parikh Flexi Cap', shortLabel: 'PPFAS' },
        { value: 'I2', label: 'HDFC Mid Cap', shortLabel: 'HDFC' },
    ];
    renderMultiSelectOptions({
        listId: 'list', labelId: 'lbl', options: opts,
        selectedSet: new Set(['I1', 'I2']), emptyLabel: 'All Funds',
        onToggleFn: 'toggle', onClearFn: 'clear',
    });
    assert.equal(dom.get('lbl').textContent, '2 Selected');
    assert.ok(dom.get('list').innerHTML.includes('Clear Selection (2)'));

    renderSingleSelectOptions({
        listId: 'list', labelId: 'lbl',
        options: [{ value: 'daily', label: 'Daily' }, { value: 'weekly', label: 'Weekly' }],
        selectedValue: 'weekly', onSelectFn: 'setIv',
    });
    assert.equal(dom.get('lbl').textContent, 'Weekly');
    assert.ok(dom.get('list').innerHTML.includes('✓'));
});

test('ui-spinner & toast: preserves idle button HTML and caps toast stack at 2', () => {
    const classes = new Set();
    const btn = {
        disabled: false,
        innerHTML: '<span>Sync Now</span>',
        dataset: {},
        classList: { toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)) },
    };
    setButtonBusy(btn, true, 'Working...');
    assert.equal(btn.disabled, true);
    assert.ok(btn.innerHTML.includes('Working...'));
    setButtonBusy(btn, false);
    assert.equal(btn.disabled, false);
    assert.equal(btn.innerHTML, '<span>Sync Now</span>');

    const box = { className: '', innerHTML: '', classList: { remove: () => {} } };
    showBoxSpinner(box, 'Loading...');
    assert.ok(box.innerHTML.includes('Loading...'));

    const host = {
        id: 'mfToastHost',
        children: [],
        get firstElementChild() { return this.children[0] || null; },
        appendChild(el) { el.remove = () => { const i = this.children.indexOf(el); if (i >= 0) this.children.splice(i, 1); }; this.children.push(el); },
    };
    globalThis.document = {
        getElementById: (id) => (id === 'mfToastHost' ? host : null),
        createElement: () => ({ className: '', innerHTML: '', classList: { add: () => {}, remove: () => {} } }),
        body: { appendChild: () => {} },
    };
    globalThis.requestAnimationFrame = (cb) => cb();
    showAppToast('Msg 1', 'info');
    showAppToast('Msg 2', 'success');
    showAppToast('Msg 3', 'warn');
    assert.equal(host.children.length, 2);
});

test.after(() => process.exit(0));
