import { mfLog, state } from './core/index.js';
import { showAppToast } from './core/index.js';
import { loadDashboard } from './overview/index.js';
import { loadChartData } from './chart/index.js';
import { loadCapitalGains } from './tax/index.js';
import { loadTransactionsExplorer, refreshHitlHub } from './ledger/index.js';
import { loadCasImportHistory } from './import/index.js';
import { loadCamsAutoSettings } from './import/index.js';
import { refreshVaultSwitcher } from './auth/index.js';
import { loadSyncHealth } from './admin/index.js';

let evtSource = null;
let lastRefreshMs = Date.now();

async function refreshActiveViews(reason) {
    lastRefreshMs = Date.now();
    mfLog.info('LiveSync', `Refreshing active views (reason: ${reason})`);
    await loadDashboard();
    await refreshHitlHub();
    if (!document.getElementById('section-chart')?.classList.contains('hidden')) await loadChartData();
    if (!document.getElementById('section-tax')?.classList.contains('hidden')) await loadCapitalGains();
    if (!document.getElementById('section-transactions')?.classList.contains('hidden')) await loadTransactionsExplorer();
    if (!document.getElementById('section-import')?.classList.contains('hidden')) {
        await loadCasImportHistory();
        await loadCamsAutoSettings();
    }
    if (!document.getElementById('subtab-maintenance')?.classList.contains('hidden')) await loadSyncHealth();
}

async function handleAppEvent(raw) {
    /** @type {any} */
    let ev = {};
    try { ev = JSON.parse(raw); } catch { ev = { kind: 'nav_updated' }; }
    const activeUid = state.viewingOwner || state.user.user_id;
    if (ev.user_id && ev.user_id !== activeUid && ev.user_id !== state.user.user_id) return;

    mfLog.info('LiveSync', `Event [${ev.kind}]`, ev);
    if (ev.kind === 'share_updated') {
        await refreshVaultSwitcher();
        if (ev.message) showAppToast(ev.message, 'info');
        return;
    }
    if (ev.kind === 'cams_sync_error') {
        if (!document.getElementById('section-import')?.classList.contains('hidden')) {
            await loadCamsAutoSettings();
        }
        if (ev.message) showAppToast(ev.message, 'warn');
        return;
    }
    if (ev.message) showAppToast(ev.message, ev.kind === 'cas_imported' ? 'success' : (ev.kind === 'cas_staged' ? 'warn' : 'info'));
    await refreshActiveViews(`sse_${ev.kind || 'update'}`);
}

export function startLiveSync() {
    if (evtSource) return;
    mfLog.info('LiveSync', 'Connecting to SSE stream /api/events');
    evtSource = new EventSource('/api/events');
    evtSource.onopen = () => mfLog.debug('LiveSync', 'SSE stream connected');
    evtSource.onerror = (e) => mfLog.warn('LiveSync', 'SSE stream interrupted; browser will auto-retry', e);
    evtSource.addEventListener('app_event', (e) => handleAppEvent(e.data));
    evtSource.addEventListener('nav_updated', (e) => handleAppEvent(e.data));
    document.addEventListener('visibilitychange', () => {
        const staleSec = Math.round((Date.now() - lastRefreshMs) / 1000);
        if (document.visibilityState === 'visible' && staleSec > 300) {
            mfLog.debug('LiveSync', `Tab became visible after ${staleSec}s; triggering refresh`);
            refreshActiveViews('tab_visible_stale');
        }
    });
}

export function stopLiveSync() {
    if (evtSource) {
        mfLog.info('LiveSync', 'Closing SSE stream');
        evtSource.close();
        evtSource = null;
    }
}
