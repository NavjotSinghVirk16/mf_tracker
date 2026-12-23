import { loadDashboard } from './overview.js';
import { loadChartData } from './chart.js?v=4';
import { loadCapitalGains } from './tax.js';

let evtSource = null;
let lastRefreshMs = Date.now();

async function refreshActiveViews() {
    lastRefreshMs = Date.now();
    await loadDashboard();
    if (!document.getElementById('section-chart')?.classList.contains('hidden')) await loadChartData();
    if (!document.getElementById('section-tax')?.classList.contains('hidden')) await loadCapitalGains();
}

export function startLiveSync() {
    if (evtSource) return;
    evtSource = new EventSource('/api/events');
    evtSource.addEventListener('nav_updated', () => {
        refreshActiveViews();
    });
    document.addEventListener('visibilitychange', () => {
        if (document.visibilityState === 'visible' && Date.now() - lastRefreshMs > 5 * 60 * 1000) {
            refreshActiveViews();
        }
    });
}

export function stopLiveSync() {
    if (evtSource) {
        evtSource.close();
        evtSource = null;
    }
}
