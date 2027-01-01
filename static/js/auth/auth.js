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

export function updatePasswordStrength() {
    if (authMode !== 'register') return;
    const val = document.getElementById('authPass').value || '';
    const bar = document.getElementById('pwStrengthBar');
    const lbl = document.getElementById('pwStrengthLabel');
    let score = 0;
    if (val.length >= 8) score++;
    if (val.length >= 12) score++;
    if (/[A-Z]/.test(val) && /[a-z]/.test(val)) score++;
    if (/[0-9]/.test(val)) score++;
    if (/[^A-Za-z0-9]/.test(val)) score++;
    const widths = ['0%', '25%', '50%', '75%', '90%', '100%'];
    const colors = ['bg-red-500', 'bg-red-500', 'bg-amber-500', 'bg-yellow-400', 'bg-emerald-500', 'bg-emerald-400'];
    const labels = ['Enter password', 'Too weak', 'Fair', 'Good', 'Strong', 'Very strong'];
    bar.style.width = widths[score];
    bar.className = `h-full transition-all duration-200 ${colors[score]}`;
    lbl.textContent = `Password strength: ${labels[score]}`;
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

export async function enterApp() {
    document.getElementById('authView').classList.add('hidden');
    ['appView', 'desktopNav', 'mobileNav', 'headerActions', 'headerStatus'].forEach(id => document.getElementById(id).classList.remove('hidden'));
    try {
        const meRes = await apiFetch('/api/auth/me');
        if (meRes.ok) {
            const m = await meRes.json();
            const prefTz = m.preferred_timezone || '';
            localStorage.setItem('mf_preferred_tz', prefTz);
            state.user = { user_id: m.user_id, role: m.role || 'user', display_name: m.display_name || '', email: m.email || '', live_updates_enabled: m.live_updates_enabled !== false, preferred_timezone: prefTz };
        }
    } catch { }
    applyRolePermissions();
    document.getElementById('soleAdminDeleteNote')?.classList.add('hidden');
    const delBtn = document.getElementById('btnOpenDeleteSelf');
    if (delBtn) delBtn.disabled = false;
    await refreshVaultSwitcher();
    if (state.user.live_updates_enabled !== false) startLiveSync();
    if (window.switchTab) await window.switchTab('overview');
    await loadDashboard();
    await window.checkPendingTxReviews?.(true);
}

