import { apiFetch, state } from '../core/index.js';
import { applyRolePermissions, refreshVaultSwitcher } from './settings.js';
import { loadDashboard } from '../overview/index.js';
import { startLiveSync, stopLiveSync } from '../live-sync.js';

let authMode = 'login';

export function togglePassVisibility(inputId, btn) {
    const el = document.getElementById(inputId);
    if (!el) return;
    const show = el.type === 'password';
    el.type = show ? 'text' : 'password';
    btn.textContent = show ? 'Hide' : 'Show';
}

function normalizeLeetClient(s) {
    return String(s || '').toLowerCase().replace(/[@4]/g, 'a').replace(/[$5]/g, 's')
        .replace(/[1!]/g, 'i').replace(/0/g, 'o').replace(/3/g, 'e').replace(/7/g, 't').replace(/8/g, 'b').replace(/[96]/g, 'g');
}

export function evaluatePasswordStrength(val, ctx = {}) {
    const minLen = Number(state.uiConfig?.min_password_length) || 8;
    const str = String(val || '');
    if (!str) return { score: 0, width: '0%', color: 'bg-red-500', label: `Minimum ${minLen} chars (A-Z, a-z, 0-9, symbol)`, leetWarn: false };
    const low = str.toLowerCase();
    const leet = normalizeLeetClient(low);
    const classes = [/[A-Z]/.test(str), /[a-z]/.test(str), /[0-9]/.test(str), /[^A-Za-z0-9]/.test(str)].filter(Boolean).length;
    const uniqRatio = new Set(str).size / Math.max(str.length, 1);
    let pct = Math.min(40, Math.round((str.length / (minLen + 6)) * 40)) + classes * 11 + Math.round(uniqRatio * 16);
    const rawTokens = [ctx.userId ?? state.user?.user_id, ctx.displayName ?? state.user?.display_name, (ctx.email ?? state.user?.email ?? '').split('@')[0]]
        .flatMap(v => String(v || '').split(/[^a-zA-Z0-9]+/)).map(t => t.toLowerCase()).filter(t => t.length >= 3);
    const tokens = Array.from(new Set(rawTokens.flatMap(t => t.length >= 5 ? [t, t.slice(0, 3)] : [t])));
    const plainMatch = tokens.some(t => low.includes(t));
    const leetMatch = !plainMatch && tokens.some(t => leet.includes(t));
    const now = new Date();
    const mShort = now.toLocaleString('en-US', { month: 'short' }).toLowerCase();
    const mLong = now.toLocaleString('en-US', { month: 'long' }).toLowerCase();
    const hasDate = low.includes(String(now.getFullYear())) || low.includes(mLong) || (mShort.length >= 3 && low.includes(mShort + String(now.getFullYear()).slice(-2)));
    const hasSeq = /(0123|1234|2345|3456|4567|5678|6789|9876|8765|7654|6543|5432|4321|3210|abcd|bcde|cdef|defg|qwerty|asdfgh|zxcvbn|password|welcome)/.test(low) || /(.)\1\1/.test(low);
    const notes = [];
    if (plainMatch) { pct -= 35; notes.push('contains name/ID'); }
    if (leetMatch) { pct -= 25; notes.push('symbol-substituted name (e.g. N@v)'); }
    if (hasDate) { pct -= 25; notes.push('contains date/year'); }
    if (hasSeq) { pct -= 20; notes.push('sequential/repeated pattern'); }
    pct = Math.max(8, Math.min(100, pct));
    const meetsReq = str.length >= minLen && classes === 4;
    const color = pct < 35 ? 'bg-red-500' : (pct < 55 ? 'bg-amber-500' : (pct < 75 ? 'bg-yellow-400' : (pct < 90 ? 'bg-emerald-500' : 'bg-emerald-400')));
    const tier = pct < 35 ? 'Weak' : (pct < 55 ? 'Fair' : (pct < 75 ? 'Good' : (pct < 90 ? 'Strong' : 'Very strong')));
    const baseText = !meetsReq ? `Required: ${minLen}+ chars & all 4 character types (${pct}%)` : `Strength: ${tier} (${pct}%)`;
    const label = notes.length ? `${baseText} — ${notes.join(', ')}` : baseText;
    return { score: Math.ceil(pct / 20), width: `${pct}%`, color, label, leetWarn: leetMatch || plainMatch || hasDate || hasSeq };
}

export function renderContextualPwMeter(inputId, containerId, ctx = {}) {
    const val = document.getElementById(inputId)?.value || '';
    const box = document.getElementById(containerId);
    if (!box) return;
    const ev = evaluatePasswordStrength(val, ctx);
    box.innerHTML = `<div class="w-full h-1.5 rounded-full bg-bg overflow-hidden"><div class="h-full transition-all duration-200 ${ev.color}" style="width:${ev.width}"></div></div>
        <div class="text-[11px] ${ev.leetWarn ? 'text-amber-300 font-medium' : 'text-slate-400'}">${ev.label}</div>`;
}

export function updatePasswordStrength() {
    if (authMode !== 'register') return;
    const val = document.getElementById('authPass').value || '';
    const bar = document.getElementById('pwStrengthBar');
    const lbl = document.getElementById('pwStrengthLabel');
    const ev = evaluatePasswordStrength(val, {
        userId: document.getElementById('authUser')?.value,
        displayName: document.getElementById('authFullName')?.value,
        email: document.getElementById('authEmail')?.value,
    });
    if (bar) {
        bar.style.width = ev.width;
        bar.className = `h-full transition-all duration-200 ${ev.color}`;
    }
    if (lbl) {
        lbl.className = `text-[11px] ${ev.leetWarn ? 'text-amber-300 font-medium' : 'text-slate-400'}`;
        lbl.textContent = ev.label;
    }
}

export function setAuthMode(mode) {
    authMode = mode;
    const isReg = mode === 'register';
    document.getElementById('tabLoginMode').className = !isReg
        ? 'py-2 text-xs font-semibold rounded-lg bg-card text-white'
        : 'py-2 text-xs font-semibold rounded-lg text-slate-400';
    document.getElementById('tabRegisterMode').className = isReg
        ? 'py-2 text-xs font-semibold rounded-lg bg-card text-white'
        : 'py-2 text-xs font-semibold rounded-lg text-slate-400';
    document.getElementById('authHeading').textContent = isReg ? 'Create Your Vault' : 'Welcome Back';
    document.getElementById('authSubheading').textContent = isReg
        ? 'Set up your profile and encrypt your personal mutual fund ledger.'
        : 'Sign in to unlock your SQLCipher-encrypted portfolio vault.';
    document.getElementById('regExtraFields').classList.toggle('hidden', !isReg);
    document.getElementById('regUserHint').classList.toggle('hidden', !isReg);
    document.getElementById('pwStrengthWrap').classList.toggle('hidden', !isReg);
    document.getElementById('regConfirmWrap').classList.toggle('hidden', !isReg);
    document.getElementById('authFullName').required = isReg;
    document.getElementById('authEmail').required = isReg;
    document.getElementById('authPassConfirm').required = isReg;
    document.getElementById('authPass').autocomplete = isReg ? 'new-password' : 'current-password';
    document.getElementById('authSubmitBtn').textContent = isReg ? 'Create Encrypted Vault' : 'Unlock Portfolio';
    document.getElementById('authError').classList.add('hidden');
    if (isReg) updatePasswordStrength();
}

export async function handleAuth(e) {
    e.preventDefault();
    const errBox = document.getElementById('authError');
    errBox.classList.add('hidden');
    const user_id = document.getElementById('authUser').value.trim();
    const password = document.getElementById('authPass').value;
    let payload = { user_id, password };
    let endpoint = '/api/auth/login';

    if (authMode === 'register') {
        const display_name = document.getElementById('authFullName').value.trim();
        const email = document.getElementById('authEmail').value.trim();
        if (password !== document.getElementById('authPassConfirm').value) {
            errBox.textContent = 'Password and confirmation password do not match.';
            errBox.classList.remove('hidden');
            return;
        }
        endpoint = '/api/auth/register';
        payload = { user_id, display_name, email, password };
    }

    try {
        const res = await fetch(endpoint, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload)
        });
        const data = await res.json();
        if (!res.ok) throw new Error(data.error || 'Authentication failed');
        sessionStorage.clear();
        if (authMode === 'register') sessionStorage.setItem('mf_onboarding_pending', '1');
        localStorage.setItem('mf_token', data.token);
        window.location.replace('/');
    } catch (err) {
        errBox.textContent = err.message;
        errBox.classList.remove('hidden');
    }
}

export async function logout() {
    if (state.token) {
        await fetch('/api/auth/logout', { method: 'POST', headers: { 'Authorization': `Bearer ${state.token}` } }).catch(() => { });
    }
    stopLiveSync();
    localStorage.removeItem('mf_token');
    sessionStorage.clear();
    window.location.replace('/');
}

export async function submitForcedPasswordChange(e) {
    e.preventDefault();
    const errEl = document.getElementById('forcedPwErr');
    const btn = document.getElementById('btnSubmitForcedPw');
    const current_password = document.getElementById('forcedPwCurrent')?.value || '';
    const new_password = document.getElementById('forcedPwNew')?.value || '';
    errEl?.classList.add('hidden');
    if (new_password !== document.getElementById('forcedPwConfirm')?.value) {
        if (errEl) { errEl.textContent = 'New password and confirmation do not match.'; errEl.classList.remove('hidden'); }
        return;
    }
    if (btn) { btn.disabled = true; btn.textContent = 'Re-Keying Vault...'; }
    try {
        const res = await apiFetch('/api/auth/change-password', {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ current_password, new_password }),
        });
        const data = await res.json().catch(() => ({}));
        if (!res.ok) throw new Error(data.error || 'Password update failed');
        sessionStorage.setItem('mf_auth_notice', data.message || 'Password updated. Please sign in with your new password.');
        localStorage.removeItem('mf_token');
        window.location.replace('/');
    } catch (err) {
        if (errEl) { errEl.textContent = err.message; errEl.classList.remove('hidden'); }
    } finally {
        if (btn) { btn.disabled = false; btn.textContent = 'Update Password & Re-Key Vault'; }
    }
}

export async function enterApp() {
    document.getElementById('authView').classList.add('hidden');
    ['appView', 'desktopNav', 'mobileNav', 'headerActions', 'headerStatus'].forEach(id => document.getElementById(id).classList.remove('hidden'));
    let mustChange = false;
    let changeReason = '';
    try {
        const meRes = await apiFetch('/api/auth/me');
        if (meRes.ok) {
            const m = await meRes.json();
            const prefTz = m.preferred_timezone || '';
            localStorage.setItem('mf_preferred_tz', prefTz);
            mustChange = Boolean(m.must_change_password);
            changeReason = m.password_change_reason || '';
            state.user = { user_id: m.user_id, role: m.role || 'user', display_name: m.display_name || '', email: m.email || '', live_updates_enabled: m.live_updates_enabled !== false, preferred_timezone: prefTz, must_change_password: mustChange };
        }
    } catch { }
    if (mustChange) {
        const reasonEl = document.getElementById('forcedPwReasonText');
        if (reasonEl) {
            reasonEl.textContent = changeReason === 'admin_reset'
                ? 'An administrator reset your password. Choose a new private password to re-encrypt your vault before continuing.'
                : 'Your password has reached the mandatory rotation age. Choose a new strong password to re-encrypt your vault before continuing.';
        }
        renderContextualPwMeter('forcedPwNew', 'forcedPwMeter');
        document.getElementById('forcedPasswordModal')?.classList.remove('hidden');
        return;
    }
    applyRolePermissions();

    document.getElementById('soleAdminDeleteNote')?.classList.add('hidden');
    const delBtn = document.getElementById('btnOpenDeleteSelf');
    if (delBtn) delBtn.disabled = false;
    await refreshVaultSwitcher();
    if (state.user.live_updates_enabled !== false) startLiveSync();
    try { await apiFetch('/api/cams-auto/flush-staged', { method: 'POST' }); } catch { }
    if (window.switchTab) await window.switchTab('overview');
    await loadDashboard();
    await window.maybeOpenOnboardingDeck?.();
    await window.checkPendingTxReviews?.(true);
}

