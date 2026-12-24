import { mfLog } from './api.js?v=5';
import { loadDashboard } from './overview.js?v=5';
import { loadChartData } from './chart.js?v=5';
import { loadCapitalGains } from './tax.js';

let evtSource = null;
let lastRefreshMs = Date.now();

async function refreshActiveViews(reason) {
    lastRefreshMs = Date.now();
    mfLog.info('LiveSync', `Refreshing active views (reason: ${reason})`);
    await loadDashboard();
    if (!document.getElementById('section-chart')?.classList.contains('hidden')) await loadChartData();
    if (!document.getElementById('section-tax')?.classList.contains('hidden')) await loadCapitalGains();
}

export function startLiveSync() {
    if (evtSource) return;
    mfLog.info('LiveSync', 'Connecting to SSE stream /api/events');
    evtSource = new EventSource('/api/events');
    evtSource.onopen = () => mfLog.debug('LiveSync', 'SSE stream connected');
    evtSource.onerror = (e) => mfLog.warn('LiveSync', 'SSE stream interrupted; browser will auto-retry', e);
    evtSource.addEventListener('nav_updated', (ev) => {
        mfLog.info('LiveSync', `Received nav_updated event: ${ev.data || ''}`);
        refreshActiveViews('sse_nav_updated');
    });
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
