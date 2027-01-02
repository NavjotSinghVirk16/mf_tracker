import { apiFetch, escHtml, showAppToast, state } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';

let obStep = 0;
let obBrowserReady = false;
let obMinDays = 7;

const OB_IMAP = { 'gmail.com': 'https://gmail.com', 'googlemail.com': 'https://gmail.com', 'yahoo.com': 'https://yahoo.com', 'yahoo.co.in': 'https://yahoo.com', 'zoho.com': 'imap.zoho.in', 'zoho.in': 'imap.zoho.in', 'icloud.com': 'https://me.com' };

export function dismissOnboardingDeck() {
    sessionStorage.removeItem('mf_onboarding_pending');
    document.getElementById('onboardingDeckModal')?.remove();
}

export function stepOnboardingDeck(delta) {
    setOnboardingStep(obStep + delta);
}

export function setOnboardingStep(idx) {
    obStep = Math.max(0, Math.min(4, idx));
    for (let i = 0; i < 5; i++) document.getElementById(`obCard_${i}`)?.classList.toggle('hidden', i !== obStep);
    const lbl = document.getElementById('obStepLabel');
    if (lbl) lbl.textContent = `Card ${obStep + 1} of 5`;
    document.getElementById('btnObBack')?.classList.toggle('hidden', obStep === 0);
    document.getElementById('btnObNext')?.classList.toggle('hidden', obStep === 4);
    document.getElementById('btnObFinish')?.classList.toggle('hidden', obStep !== 4);
}
export async function finishOnboardingDeck() {
    const btn = document.getElementById('btnObFinish');
    if (btn) { btn.disabled = true; btn.textContent = 'Saving...'; }
    const profPayload = {
        display_name: state.user.display_name || '', email: state.user.email || '',
        zero_knowledge_mode: Boolean(document.getElementById('obZkMode')?.checked),
        short_horizon_return_mode: document.getElementById('obRetMode')?.value || 'simple_under_1y',
        zoom_return_mode: document.getElementById('obZoomMode')?.value || 'keep_portfolio_mode',
        hitl_reversal_level: document.getElementById('obHitlLevel')?.value || 'always',
        preferred_timezone: document.getElementById('obTzSelect')?.value || '',
        live_updates_enabled: Boolean(document.getElementById('obLiveToggle')?.checked),
    };
    await apiFetch('/api/auth/profile', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(profPayload) });
    const email = (document.getElementById('obImapEmail')?.value || '').trim();
    const appPwd = (document.getElementById('obImapPwd')?.value || '').trim();
    const pan = (document.getElementById('obPan')?.value || '').trim().toUpperCase();
    const pdfPwd = (document.getElementById('obPdfPwd')?.value || '').trim();
    if (email && (appPwd || pan || pdfPwd)) {
        const autoScan = Boolean(document.getElementById('obAutoScan')?.checked);
        await apiFetch('/api/cams-auto/settings', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ enabled: autoScan, imap_host: document.getElementById('obImapHost')?.value || 'https://gmail.com', imap_port: 993, imap_username: email, imap_app_password: appPwd || null, cams_pan: pan, cas_pdf_password: pdfPwd || null }) });
        const fetchFull = Boolean(document.getElementById('obFetchFull')?.checked);
        if (obBrowserReady && (autoScan || fetchFull)) {
            await apiFetch('/api/browser/schedule', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ enabled: autoScan, interval_days: obMinDays, fetch_full_history_now: fetchFull }) });
        }
    }
    dismissOnboardingDeck();
    showAppToast('Preferences saved! Welcome to MF Tracker.', 'success');
    await loadDashboard();
}

export async function maybeOpenOnboardingDeck() {
    if (sessionStorage.getItem('mf_onboarding_pending') !== '1') return;
    const [bRes, sRes] = await Promise.all([apiFetch('/api/browser/status').catch(() => null), apiFetch('/api/browser/schedule').catch(() => null)]);
    obBrowserReady = Boolean(bRes?.ok && (await bRes.json()).enabled);
    obMinDays = sRes?.ok ? Math.max(1, (await sRes.json()).min_interval_days || 7) : 7;
    const regEmail = (state.user?.email || '').trim();
    const dom = regEmail.split('@')[1]?.toLowerCase() || '';
    const hostGuess = OB_IMAP[dom] || 'https://gmail.com';
    const html = `<div id="onboardingDeckModal" class="fixed inset-0 z-50 bg-black/80 backdrop-blur-sm flex items-center justify-center p-4"><div class="bg-card border border-blue-500/40 rounded-2xl max-w-lg w-full p-5 space-y-4 shadow-2xl text-xs">
        <div class="flex items-center justify-between gap-2 pb-2 border-b border-border"><span id="obStepLabel" class="font-bold text-blue-300">Card 1 of 5</span><button type="button" onclick="dismissOnboardingDeck()" class="px-2.5 py-1 rounded-lg bg-bg hover:bg-cardHover border border-border text-[11px] text-slate-300">Use Recommended Defaults (Skip Setup)</button></div>
        <div id="obCard_0" class="space-y-2.5"><h3 class="text-base font-bold">1. Vault Privacy Mode</h3><p class="text-slate-400">Choose between delegated key storage (recommended for background auto-sync &amp; family sharing) or Strict Zero-Knowledge mode.</p><label class="flex items-center gap-2.5 p-3 rounded-xl bg-bg border border-border"><input id="obZkMode" type="checkbox" class="rounded" /><span>Enable <b>Strict Zero-Knowledge Mode</b> (offline IMAP PDFs queue encrypted until login)</span></label></div>
        <div id="obCard_1" class="hidden space-y-2.5"><h3 class="text-base font-bold">2. Returns &amp; Chart Display</h3><div><label class="block text-slate-400 mb-1">Short-Horizon Return Calculation</label><select id="obRetMode" style="color-scheme:dark" class="w-full px-3 py-2 rounded-xl bg-bg border border-border"><option value="simple_under_1y">Simple Return (&lt; 1 Year), XIRR (&ge; 1 Year) — SEBI Standard</option><option value="simple_under_30d">Simple Return (&lt; 30 Days), XIRR (&ge; 30 Days)</option><option value="always_xirr">Always XIRR (Annualized from Day 1)</option></select></div><div><label class="block text-slate-400 mb-1">Zoomed Chart Window Mode</label><select id="obZoomMode" style="color-scheme:dark" class="w-full px-3 py-2 rounded-xl bg-bg border border-border"><option value="keep_portfolio_mode">Keep Portfolio Horizon Mode (Recommended)</option><option value="apply_window_threshold">Apply Threshold to Zoomed Window Span</option></select></div></div>
        <div id="obCard_2" class="hidden space-y-2.5"><h3 class="text-base font-bold">3. Transaction Reversal Review</h3><p class="text-slate-400">Choose when bounced SIPs or duplicate entries pause for confirmation.</p><select id="obHitlLevel" style="color-scheme:dark" class="w-full px-3 py-2 rounded-xl bg-bg border border-border"><option value="always">Always Ask (Recommended)</option><option value="high">Auto-Accept High Confidence</option><option value="medium">Auto-Accept High &amp; Medium Confidence</option><option value="low">Auto-Accept All Except Unclear</option></select></div>
        <div id="obCard_3" class="hidden space-y-2.5"><h3 class="text-base font-bold">4. Display Timezone &amp; Live Alerts</h3><div><label class="block text-slate-400 mb-1">Display Timezone</label><select id="obTzSelect" style="color-scheme:dark" class="w-full px-3 py-2 rounded-xl bg-bg border border-border"><option value="">Auto (Browser Local)</option><option value="Asia/Kolkata">Asia/Kolkata (IST)</option><option value="UTC">UTC</option></select></div><label class="flex items-center gap-2.5 p-3 rounded-xl bg-bg border border-border"><input id="obLiveToggle" type="checkbox" checked class="rounded" /><span>Enable Live UI Updates &amp; Toast Notifications</span></label></div>
        <div id="obCard_4" class="hidden space-y-2.5"><h3 class="text-base font-bold">5. Optional Auto-CAS Sync Setup</h3><p class="text-slate-400">Connect your inbox to auto-import CAMS statements (or skip and upload manually anytime).</p><div class="grid grid-cols-2 gap-2"><input id="obImapEmail" type="email" value="${escHtml(regEmail)}" placeholder="Email ID" class="px-2.5 py-1.5 rounded-xl bg-bg border border-border" /><input id="obImapHost" type="text" value="${escHtml(hostGuess)}" placeholder="IMAP Host" class="px-2.5 py-1.5 rounded-xl bg-bg border border-border" /><input id="obPan" type="text" maxlength="10" placeholder="CAMS PAN" class="px-2.5 py-1.5 rounded-xl bg-bg border border-border uppercase font-mono" /><input id="obPdfPwd" type="password" placeholder="CAS PDF Password" class="px-2.5 py-1.5 rounded-xl bg-bg border border-border" /><input id="obImapPwd" type="password" placeholder="IMAP App Password" class="col-span-2 px-2.5 py-1.5 rounded-xl bg-bg border border-border" /></div><label class="flex items-center gap-2"><input id="obAutoScan" type="checkbox" checked /><span>Enable 15m Inbox Auto-Scan</span></label>${obBrowserReady ? `<label class="flex items-center gap-2 text-indigo-300"><input id="obFetchFull" type="checkbox" checked /><span>Request Full-History CAS (1970-01-01 → Today) Now</span></label>` : ''}</div>
        <div class="flex justify-between pt-2 border-t border-border"><button type="button" id="btnObBack" onclick="stepOnboardingDeck(-1)" class="hidden px-3.5 py-1.5 rounded-xl bg-bg border border-border">← Back</button><div class="ml-auto flex gap-2"><button type="button" id="btnObNext" onclick="stepOnboardingDeck(1)" class="px-4 py-1.5 rounded-xl bg-blue-600 hover:bg-blue-500 font-semibold text-white">Next →</button><button type="button" id="btnObFinish" onclick="finishOnboardingDeck()" class="hidden px-4 py-1.5 rounded-xl bg-emerald-600 hover:bg-emerald-500 font-semibold text-white">Save &amp; Finish</button></div></div>
    </div></div>`;
    document.body.insertAdjacentHTML('beforeend', html);
    setOnboardingStep(0);
}
