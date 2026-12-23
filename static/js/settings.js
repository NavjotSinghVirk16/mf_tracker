import { apiFetch, state, escHtml } from './api.js';

export function applyRolePermissions() {
    const isAdmin = state.user.role === 'admin';
    const roleBadge = document.getElementById('headerRoleBadge');
    if (roleBadge) {
        roleBadge.textContent = isAdmin ? 'Admin' : 'Standard';
        roleBadge.className = isAdmin
            ? 'hidden sm:inline-flex px-2 py-1 rounded-lg bg-purple-600/20 text-purple-300 border border-purple-500/30 text-[11px] font-semibold uppercase'
            : 'hidden sm:inline-flex px-2 py-1 rounded-lg bg-slate-800 text-slate-300 border border-border text-[11px] font-semibold uppercase';
    }
    document.getElementById('btnSubtabUsers')?.classList.toggle('hidden', !isAdmin);
    document.getElementById('btnSubtabMaintenance')?.classList.toggle('hidden', !isAdmin);
}

export async function loadAccountProfile() {
    const res = await apiFetch('/api/auth/profile');
    if (!res.ok) return;
    const data = await res.json();
    const p = data.profile;
    const st = data.portfolio_stats;

    state.user.role = p.role || state.user.role;
    applyRolePermissions();
    document.getElementById('accUserIdBadge').textContent = `@${p.user_id}`;
    document.getElementById('accRoleBadge').textContent = p.role || 'user';
    document.getElementById('accDisplayName').value = p.display_name || '';
    document.getElementById('accEmail').value = p.email || '';
    document.getElementById('accMetaDates').textContent = `Created: ${p.created_at} • Updated: ${p.updated_at}`;

    document.getElementById('accStatsGrid').innerHTML = `
        <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Folios</span><b>${st.total_folios}</b></div>
        <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Transactions</span><b>${st.total_transactions}</b></div>
        <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">CAS Imports</span><b>${st.total_cas_imports}</b></div>
    `;

    document.getElementById('accFoliosList').innerHTML = st.folios.map(f => `
        <div class="bg-bg border border-border rounded-xl p-3 text-xs flex items-center justify-between gap-2">
          <div>
            <div class="font-semibold">${escHtml(f.amc_name || 'AMC')} — Folio ${escHtml(f.folio_no)}</div>
            <div class="text-[11px] text-slate-400">${escHtml(f.investor_name || 'Investor')} ${f.pan ? `• PAN: ${escHtml(f.pan)}` : ''}</div>
          </div>
          ${f.kyc_status ? `<span class="px-2 py-0.5 rounded bg-emerald-500/15 text-emerald-400 text-[10px]">${escHtml(f.kyc_status)}</span>` : ''}
        </div>
    `).join('');
}

export async function handleSaveProfile(e) {
    e.preventDefault();
    const msg = document.getElementById('accProfileMsg');
    msg.textContent = 'Saving...';
    const display_name = document.getElementById('accDisplayName').value;
    const email = document.getElementById('accEmail').value;

    const res = await apiFetch('/api/auth/profile', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ display_name, email })
    });
    const data = await res.json();
    msg.className = res.ok ? 'text-xs text-emerald-400' : 'text-xs text-red-400';
    msg.textContent = res.ok ? 'Profile saved.' : (data.error || 'Failed saving profile');
}

export async function handleChangePassword(e) {
    e.preventDefault();
    const msg = document.getElementById('pwStatusMsg');
    const btn = document.getElementById('pwSubmitBtn');
    const current_password = document.getElementById('pwCurrent').value;
    const new_password = document.getElementById('pwNew').value;

    msg.classList.add('hidden');
    if (new_password !== document.getElementById('pwConfirm').value) {
        msg.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        msg.textContent = 'New password and confirmation do not match.';
        msg.classList.remove('hidden');
        return;
    }

    btn.disabled = true;
    btn.textContent = 'Re-Encrypting Vault...';
    try {
        const res = await apiFetch('/api/auth/change-password', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ current_password, new_password })
        });
        const data = await res.json();
        if (!res.ok) throw new Error(data.error || 'Password change failed');
        msg.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        msg.textContent = data.message;
        msg.classList.remove('hidden');
        ['pwCurrent', 'pwNew', 'pwConfirm'].forEach(id => document.getElementById(id).value = '');
    } catch (err) {
        msg.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        msg.textContent = err.message;
        msg.classList.remove('hidden');
    } finally {
        btn.disabled = false;
        btn.textContent = 'Update Password & Re-Encrypt DB';
    }
}

