import test from 'node:test';
import assert from 'node:assert/strict';

globalThis.localStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
globalThis.sessionStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };

const { state, isReadOnlyView, apiFetch } = await import('../static/js/core/index.js');
const { renderMultiSelectOptions, renderSingleSelectOptions } = await import('../static/js/chart/index.js');
const { setButtonBusy, showBoxSpinner } = await import('../static/js/core/index.js');
const { showAppToast } = await import('../static/js/core/index.js');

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
    state.viewingOwner = '';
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
test('cams-auto: toggles Request New CAS button from /api/browser/status and submits CAS request', async () => {
    const mkClasses = (init = []) => {
        const set = new Set(init);
        return {
            toggle: (c, force) => (force === undefined ? (set.has(c) ? set.delete(c) : set.add(c)) : (force ? set.add(c) : set.delete(c))),
            add: (c) => set.add(c),
            remove: (c) => set.delete(c),
            contains: (c) => set.has(c),
        };
    };
    const mkEl = (extra = {}) => ({ value: '', textContent: '', innerHTML: '', className: '', checked: false, dataset: {}, classList: mkClasses(['hidden']), ...extra });
    const els = new Map([
        ['camsManualReqFrame', mkEl()], ['camsReqFromDate', mkEl({ value: '2024-04-01' })], ['camsReqToDate', mkEl({ value: '2025-03-31' })],
        ['camsReqDryRun', mkEl({ checked: true })], ['camsReqDateErr', mkEl()],
        ['btnRequestCamsCas', mkEl()], ['btnToggleCamsDrawer', mkEl()], ['camsAutomationDrawer', mkEl()],
        ['camsAutoReqIntervalWrap', mkEl()], ['camsReqIntervalDays', mkEl({ value: '7' })], ['camsAutoGenToggle', mkEl()],
        ['camsAutoEnabled', mkEl()], ['camsImapHost', mkEl()], ['camsImapPort', mkEl()],
        ['camsImapUser', mkEl({ value: 'navjot@example.com' })], ['camsImapMailbox', mkEl()],
        ['camsUnseenOnly', mkEl()], ['camsMaxEmails', mkEl({ value: '1' })], ['camsSubjectFilter', mkEl()],
        ['camsPanInput', mkEl({ value: 'abcde1234f' })], ['camsAppPwd', mkEl()],
        ['camsPdfPwd', mkEl({ value: 'MyCasPwd1!' })],
        ['camsAutoStatusBox', mkEl()], ['camsLastSyncMeta', mkEl()], ['camsBtnSyncHint', mkEl()],
    ]);
    globalThis.document = { getElementById: (id) => els.get(id) || null };

    let postedCasBody = null;
    globalThis.fetch = async (url, opts = {}) => {
        if (url === '/api/cams-auto/settings' && (!opts.method || opts.method === 'GET')) {
            return { ok: true, status: 200, json: async () => ({ server_auto_enabled: true, enabled: false, imap_host: 'localhost', imap_username: 'navjot@example.com', has_imap_app_password: true, cams_pan: 'ABCDE1234F' }) };
        }
        if (url === '/api/browser/status') {
            return { ok: true, status: 200, json: async () => ({ enabled: true, mode: 'host' }) };
        }
        if ((url === '/api/cams-auto/settings' || url === '/api/browser/schedule') && opts.method === 'POST') {
            return { ok: true, status: 200, text: async () => '{}' };
        }
        if (url === '/api/browser/cams-cas-request') {
            postedCasBody = JSON.parse(opts.body);
            return { ok: true, status: 200, json: async () => ({ submitted: true, message: 'CAS request submitted' }) };
        }
        return { ok: false, status: 404, json: async () => ({}) };
    };
    const { loadCamsAutoSettings, triggerCamsCasRequest, toggleCamsAutomationDrawer } = await import('../static/js/import/index.js');
    await loadCamsAutoSettings();
    assert.equal(els.get('camsManualReqFrame').classList.contains('hidden'), false);
    assert.equal(els.get('camsAutomationDrawer').classList.contains('hidden'), true);
    toggleCamsAutomationDrawer();
    assert.equal(els.get('camsAutomationDrawer').classList.contains('hidden'), false);

    await triggerCamsCasRequest();
    assert.equal(postedCasBody.email, 'navjot@example.com');
    assert.equal(postedCasBody.pan, 'ABCDE1234F');
    assert.equal(postedCasBody.pdf_password, 'MyCasPwd1!');
    assert.equal(postedCasBody.from_date, '2024-04-01');
    assert.equal(postedCasBody.to_date, '2025-03-31');
    assert.equal(postedCasBody.dry_run, true);
    assert.ok(els.get('camsAutoStatusBox').textContent.includes('CAS request submitted'));

    els.get('camsPdfPwd').value = '';
    globalThis.fetch = async (url, opts = {}) => {
        if (url === '/api/cams-auto/settings' && (!opts.method || opts.method === 'GET')) {
            return { ok: true, status: 200, json: async () => ({ server_auto_enabled: true, enabled: false, imap_host: 'localhost', imap_username: 'navjot@example.com', has_imap_app_password: true, cams_pan: 'ABCDE1234F', has_cas_pdf_password: true }) };
        }
        if (url === '/api/browser/status') return { ok: true, status: 200, json: async () => ({ enabled: true }) };
        if ((url === '/api/cams-auto/settings' || url === '/api/browser/schedule') && opts.method === 'POST') return { ok: true, status: 200, text: async () => '{}' };
        if (url === '/api/browser/cams-cas-request') {
            postedCasBody = JSON.parse(opts.body);
            return { ok: true, status: 200, json: async () => ({ submitted: true, message: 'CAS request submitted via saved password' }) };
        }
        return { ok: false, status: 404, json: async () => ({}) };
    };
    await loadCamsAutoSettings();
    await triggerCamsCasRequest();
    assert.equal(postedCasBody.pdf_password, '');
    assert.ok(els.get('camsAutoStatusBox').textContent.includes('saved password'));
});
// ============================================================================
// CRITICAL BUSINESS LOGIC INVARIANT — DO NOT WEAKEN OR MODIFY ASSERTIONS
// Guards CAS import "Only with Transactions" filter & red circular info badge.
// ============================================================================
test('CRITICAL INVARIANT: import history filter and red circular info badge', async () => {
    const listEl = { innerHTML: '' };
    const toggleEl = { checked: true };
    globalThis.document = {
        getElementById: (id) => (id === 'casHistoryList' ? listEl : (id === 'casChangesOnlyToggle' ? toggleEl : null)),
        addEventListener: () => {},
    };
    globalThis.fetch = async () => ({
        ok: true,
        status: 200,
        json: async () => [
            { id: 1, file_name: 'empty_scan.pdf', statement_from: '2026-12-01', statement_to: '2026-12-28', inserted_count: 0, skipped_count: 10, active_tx_count: 0, imported_at: '2026-12-28 10:00:00' },
            { id: 2, file_name: 'legacy_full.pdf', statement_from: '2015-01-01', statement_to: '2026-03-31', inserted_count: 0, skipped_count: 0, active_tx_count: 1173, imported_at: '2026-04-01 10:00:00' },
        ],
    });

    const { loadCasImportHistory, renderCasImportHistory } = await import('../static/js/import/index.js');
    const { partialInfoBadge } = await import('../static/js/core/index.js');

    await loadCasImportHistory();
    assert.ok(!listEl.innerHTML.includes('empty_scan.pdf'), 'Zero-transaction scan must be hidden when toggle is checked');
    assert.ok(listEl.innerHTML.includes('legacy_full.pdf'), 'Historical batch with active_tx_count > 0 must remain visible');

    toggleEl.checked = false;
    renderCasImportHistory();
    assert.ok(listEl.innerHTML.includes('empty_scan.pdf'), 'Unchecking toggle must reveal all scans');

    const badge = partialInfoBadge('Missing prior CAS');
    assert.ok(badge.includes('bg-rose-500/20') && badge.includes('>!<') && badge.includes('onmouseenter') && badge.includes('onpointerdown'));

    const { ambiguousInfoBadge } = await import('../static/js/core/index.js');
    const ambBadge = ambiguousInfoBadge();
    assert.ok(ambBadge.includes('bg-amber-500/20') && ambBadge.includes('>!<') && ambBadge.includes('openHitlReviewModal') && ambBadge.includes('onpointerdown'));
});
test('transactions & tax-lots: display gross out-of-pocket amount and individual tax details', async () => {
    const els = new Map([
        ['txExplorerList', { innerHTML: '' }],
        ['txSummaryGrid', { innerHTML: '' }],
        ['taxLotsList', { innerHTML: '' }],
    ]);
    globalThis.document = {
        getElementById: (id) => els.get(id) || null,
        querySelector: () => null,
        querySelectorAll: () => [],
    };
    globalThis.fetch = async () => ({
        ok: true,
        status: 200,
        json: async () => [{
            id: 1, folio_no: '123', amc_name: 'PPFAS', isin: 'INF879O01027',
            fund_name: 'Parag Parikh Flexi Cap', category: 'Equity', tx_date: '2026-01-10',
            tx_type: 'SIP', description: 'Monthly SIP', units: 50, nav: 100,
            gross_amount: 5000, stamp_duty: 0.25, stt: 0, net_amount: 4999.75,
        }],
    });

    const { loadTransactionsExplorer } = await import('../static/js/ledger/index.js');
    await loadTransactionsExplorer();
    const txHtml = els.get('txExplorerList').innerHTML;
    assert.ok(txHtml.includes('5,000.00'), 'Gross out-of-pocket amount must be headline figure');
    assert.ok(txHtml.includes('Stamp: ₹0.25') && txHtml.includes('4,999.75'), 'Tax & after-tax net must appear in details');

    const { setTaxLotsData } = await import('../static/js/tax/index.js');
    setTaxLotsData([{
        financial_year: '2025-26', folio: '123', isin: 'INF879O01027', fund_name: 'Parag Parikh Flexi Cap',
        category: 'Equity', purchase_date: '2024-01-01', sale_date: '2026-02-01', holding_days: 762,
        gain_term: 'LTCG', units_sold: 50, purchase_nav: 80, sale_nav: 200,
        cost_of_acquisition: 4000, net_sale_consideration: 9999, stt_paid: 1, capital_gain: 5999,
    }]);
    const lotHtml = els.get('taxLotsList').innerHTML;
    assert.ok(lotHtml.includes('10,000.00'), 'Gross sale value must be headline figure');
    assert.ok(lotHtml.includes('STT: ₹1.00') && lotHtml.includes('9,999.00'), 'STT & net payout must appear in details');
});
test('HTML inline event handlers all exist on window in static/js/main.js', async () => {
    const fs = await import('node:fs');
    const path = await import('node:path');
    const mainJs = fs.readFileSync('static/js/main.js', 'utf8');
    const winBlock = mainJs.match(/Object\.assign\(window,\s*\{([\s\S]*?)\}\);/)?.[1] || '';
    const exported = new Set(winBlock.split(',').map(s => s.trim().split(':')[0].trim()).filter(Boolean));

    const htmlFiles = [
        'static/index.html',
        ...fs.readdirSync('static/partials').filter(f => f.endsWith('.html')).map(f => path.join('static/partials', f)),
    ];
    const missing = [];
    for (const file of htmlFiles) {
        const html = fs.readFileSync(file, 'utf8');
        for (const m of html.matchAll(/\bon(?:click|change|input|submit|dragenter|dragover|dragleave|drop)="([^"]+)"/g)) {
            for (const call of m[1].matchAll(/(?:^|[;\s])([a-zA-Z_$][a-zA-Z0-9_$]*)\s*\(/g)) {
                const fn = call[1];
                if (!['if', 'confirm', 'alert', 'event', 'setTimeout', 'clearTimeout'].includes(fn) && !exported.has(fn)) {
                    missing.push(`${file}: ${fn}()`);
                }
            }
        }
    }
    assert.deepEqual(missing, [], `Inline HTML handlers missing from Object.assign(window, ...) in main.js: ${missing.join(', ')}`);
});

test('refreshVaultSwitcher: toggles ro-vault-theme border accent class without layout banner', async () => {
    const bodyClasses = new Set();
    const els = new Map([
        ['vaultSwitcherSelect', { innerHTML: '', classList: { toggle: () => {} } }],
        ['mobileVaultSwitcherSelect', { innerHTML: '', classList: { toggle: () => {} } }],
        ['mobileVaultBar', { classList: { toggle: () => {} } }],
        ['mobileVaultBarLabel', { textContent: '', className: '' }],
    ]);
    globalThis.document = {
        body: { classList: { toggle: (c, on) => (on ? bodyClasses.add(c) : bodyClasses.delete(c)) } },
        getElementById: (id) => els.get(id) || null,
        querySelectorAll: () => [],
    };
    globalThis.fetch = async () => ({
        ok: true,
        status: 200,
        json: async () => ({
            shared_with_me: [{ user_id: 'alice', scopes: { can_chart: true, can_tax: true, can_transactions: true, can_export: true } }],
        }),
    });

    const { refreshVaultSwitcher } = await import('../static/js/auth/index.js');
    state.user.user_id = 'navjot';
    state.viewingOwner = 'alice';
    await refreshVaultSwitcher();
    assert.equal(bodyClasses.has('ro-vault-theme'), true);
    assert.equal(els.get('mobileVaultBarLabel').textContent, 'Read-Only Vault:');

    state.viewingOwner = '';
    await refreshVaultSwitcher();
    assert.equal(bodyClasses.has('ro-vault-theme'), false);
    assert.equal(els.get('mobileVaultBarLabel').textContent, 'Active Vault:');
});

test('loadDashboard: skips /api/portfolio-history when vault has zero funds', async () => {
    const els = new Map([
        ['kpiCurrent', { textContent: '' }], ['kpiInvested', { textContent: '' }], ['kpiTaxBasis', { textContent: '' }], ['allocTotalLabel', { textContent: '' }],
        ['kpiToday', { textContent: '', className: '' }], ['kpiUnrealised', { textContent: '', className: '' }],
        ['kpiUnrealisedPct', { textContent: '' }], ['kpiTotalGain', { textContent: '', innerHTML: '', className: '' }],
        ['kpiRealised', { textContent: '' }], ['kpiXirr', { innerHTML: '', className: '' }],
        ['allocBar', { innerHTML: '' }], ['allocLegend', { innerHTML: '' }], ['holdingsContainer', { innerHTML: '' }],
    ]);
    globalThis.document = { getElementById: (id) => els.get(id) || null, querySelectorAll: () => [] };
    const calledUrls = [];
    globalThis.fetch = async (url) => {
        calledUrls.push(url);
        return {
            ok: true, status: 200,
            json: async () => ({
                funds: [], exited_funds: [], overall_current_value: 0, overall_invested: 0,
                overall_todays_gain: 0, overall_unrealised_gain: 0, overall_gain: 0,
                overall_realised_gain: 0, overall_xirr: 0, has_partial_history: false,
            }),
        };
    };
    const { loadDashboard } = await import('../static/js/overview/index.js');
    await loadDashboard();
    assert.deepEqual(calledUrls, ['/api/dashboard']);
});

test('settings: #subtab-about exists in settings.html and loadAboutInfo renders metadata', async () => {
    const fs = await import('node:fs');
    const html = fs.readFileSync('static/partials/settings.html', 'utf8');
    assert.ok(html.includes('id="subtab-about"') && html.includes('id="aboutContentContainer"'));

    const box = { innerHTML: '' };
    globalThis.document = { getElementById: (id) => (id === 'aboutContentContainer' ? box : null), querySelectorAll: () => [] };
    globalThis.fetch = async () => ({
        ok: true, status: 200,
        json: async () => ({
            name: 'MF Tracker', version: '1.1.0-beta.1', server_tz: 'Asia/Kolkata',
            architecture_summary: 'Self-hosted tracker', license_title: 'Proprietary',
            copyright: 'Copyright (c) 2026 Navjot Singh Virk', license_summary: 'All Rights Reserved.',
            dependencies: [{ name: 'Axum', license: 'MIT', role: 'HTTP' }],
            disclaimers: ['Informational Use Only'],
        }),
    });
    const { loadAboutInfo } = await import('../static/js/auth/index.js');
    await loadAboutInfo();
    assert.ok(box.innerHTML.includes('v1.1.0-beta.1') && box.innerHTML.includes('Informational Use Only'));
});

test('settings: handleSaveAiAssistant saves personal key and updates status pill without reload', async () => {
    const els = new Map([
        ['accDisplayName', { value: 'Navjot' }],
        ['accEmail', { value: 'n@t.com' }],
        ['accGeminiKeyInput', { value: 'AIzaTestKey999', placeholder: '' }],
        ['aiFeatIsinToggle', { checked: true }],
        ['aiFeatTxToggle', { checked: false }],
        ['aiFeatTaxToggle', { checked: false }],
        ['aiAssistantStatusPill', { textContent: '', className: '' }],
        ['btnClearGeminiKey', { classList: { toggle: () => {} } }],
        ['aiAssistantMsg', { textContent: '', className: '' }],
    ]);
    globalThis.document = { getElementById: (id) => els.get(id) || null, querySelectorAll: () => [] };
    globalThis.fetch = async (_url, opts) => {
        const body = JSON.parse(opts.body);
        assert.equal(body.gemini_api_key, 'AIzaTestKey999');
        return {
            ok: true, status: 200,
            json: async () => ({
                has_gemini_api_key: true,
                ai_status: { source: 'user_key', server_fallback_available: false },
                ai_features: body.ai_features,
            }),
        };
    };
    const { handleSaveAiAssistant } = await import('../static/js/auth/index.js');
    let prevented = false;
    await handleSaveAiAssistant({ preventDefault: () => { prevented = true; } });
    assert.equal(prevented, true);
    assert.equal(els.get('aiAssistantStatusPill').textContent, 'Personal Key Active');
    assert.equal(els.get('accGeminiKeyInput').value, '');
});

test('cas-review: renders unified mismatch card with separate profile sync checkboxes and trust actions', async () => {
    const { buildUnifiedCasReviewCardHtml } = await import('../static/js/ledger/index.js');
    const html = buildUnifiedCasReviewCardHtml({
        rule_key: 'pan:ZZZZZ9999Z', source: 'imap',
        investor_name: 'RAHUL SHARMA', investor_email: 'rahul@example.com', investor_pan: 'ZZZZZ9999Z',
        statement_from: '2025-04-01', statement_to: '2026-03-31', batch_count: 2, staged_tx_count: 14,
        mismatches: [
            { field_key: 'name', field: 'Investor Name', existing_value: 'Navjot', cas_value: 'RAHUL SHARMA', matches_prior_cas: false },
            { field_key: 'email', field: 'Email Address', existing_value: 'nav@example.com', cas_value: 'rahul@example.com', matches_prior_cas: false },
        ],
    }, { isModal: false });
    assert.ok(html.includes('IMAP Auto-Fetch') && html.includes('Update Profile Display Name') && html.includes('Update Profile Email Address'));
    assert.ok(html.includes('Import &amp; Always Auto-Sync') && html.includes('Discard &amp; Auto-Reject Future'));
});

test.after(() => process.exit(0));
