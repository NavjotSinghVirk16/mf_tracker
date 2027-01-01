import { apiFetch, state, escHtml, formatBytes, formatUtcToLocal, mfLog } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';
import { setButtonBusy, showBoxSpinner } from '../core/index.js';

export async function loadAdminUsers() {
    const listEl = document.getElementById('adminUsersList');
    listEl.innerHTML = `<div class="text-xs text-slate-400">Loading users...</div>`;
    const res = await apiFetch('/api/admin/users');
    if (!res.ok) {
        const err = await res.json().catch(() => ({}));
        listEl.innerHTML = `<div class="text-xs text-red-400">${escHtml(err.error || 'Failed loading users')}</div>`;
        return;
    }
    const users = await res.json();
    listEl.innerHTML = users.map(u => {
        const isSelf = u.user_id === state.user.user_id;
        const isAdmin = u.role === 'admin';
        const nextRole = isAdmin ? 'user' : 'admin';
        const roleBadgeClass = isAdmin
            ? 'bg-purple-500/20 text-purple-300 border border-purple-500/30'
            : 'bg-slate-800 text-slate-300';
        const selfTag = isSelf ? '<span class="px-1.5 py-0.5 rounded bg-blue-500/20 text-blue-300 text-[10px]">You</span>' : '';
        const deleteBtn = !isSelf
            ? `<button type="button" onclick="deleteUserAccount('${escHtml(u.user_id)}')" class="px-2.5 py-1.5 rounded-lg bg-red-600/20 hover:bg-red-600/30 text-red-300 border border-red-500/30 text-[11px] font-medium">Delete</button>`
            : '';
        const dailyOn = Boolean(u.allow_daily_cas_requests);
        const dailyBtn = !isAdmin
            ? `<button type="button" onclick="toggleDailyCasPrivilege('${escHtml(u.user_id)}', ${!dailyOn})" class="px-2.5 py-1.5 rounded-lg ${dailyOn ? 'bg-indigo-600/25 text-indigo-300 border-indigo-500/40' : 'bg-card text-slate-300 border-border'} hover:bg-cardHover border text-[11px] font-medium">1d CAS: ${dailyOn ? 'ON' : 'OFF'}</button>`
            : '';

        return `<div class="bg-bg border border-border rounded-xl p-3.5 flex flex-wrap items-center justify-between gap-3 text-xs">
          <div class="space-y-0.5">
            <div class="flex items-center gap-2">
              <span class="font-bold text-slate-100">${escHtml(u.display_name || u.user_id)}</span>
              <span class="text-slate-400">@${escHtml(u.user_id)}</span>
              <span class="px-2 py-0.5 rounded text-[10px] font-bold uppercase ${roleBadgeClass}">${escHtml(u.role)}</span>
              ${selfTag}
            </div>
            <div class="text-[11px] text-slate-400">${u.email ? escHtml(u.email) + ' • ' : ''}Vault Size: <b>${formatBytes(u.db_size_bytes)}</b> • Joined: ${escHtml(formatUtcToLocal(u.created_at))}</div>
          </div>
          <div class="flex flex-wrap items-center gap-1.5">
            ${dailyBtn}
            <button type="button" onclick="toggleUserRole('${escHtml(u.user_id)}', '${nextRole}')" class="px-2.5 py-1.5 rounded-lg bg-card hover:bg-cardHover border border-border text-[11px] font-medium">${isAdmin ? 'Make Standard User' : 'Promote to Admin'}</button>

            <button type="button" onclick="openResetModal('${escHtml(u.user_id)}')" class="px-2.5 py-1.5 rounded-lg bg-amber-600/20 hover:bg-amber-600/30 text-amber-300 border border-amber-500/30 text-[11px] font-medium">Reset Password</button>
            ${deleteBtn}
          </div>
        </div>`;
    }).join('');
}

function showAdminUserAlert(msg, ok) {
    const box = document.getElementById('adminUserAlert');
    box.className = ok
        ? 'rounded-xl p-3 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300'
        : 'rounded-xl p-3 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
    box.textContent = msg;
    box.classList.remove('hidden');
}

export async function toggleDailyCasPrivilege(userId, allow) {
    const res = await apiFetch(`/api/admin/users/${encodeURIComponent(userId)}/daily-cas-privilege`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ allow_daily_cas_requests: allow }),
    });
    const data = await res.json().catch(() => ({}));
    if (!res.ok) return showAdminUserAlert(data.error || 'Failed updating 1-day CAS privilege', false);
    showAdminUserAlert(`1-day CAS request privilege ${allow ? 'enabled' : 'disabled'} for '@${userId}'.`, true);
    await loadAdminUsers();
}

export async function toggleUserRole(userId, newRole) {
    if (!confirm(`Change role for '@${userId}' to '${newRole}'?`)) return;
    const res = await apiFetch(`/api/admin/users/${encodeURIComponent(userId)}/role`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ role: newRole })
    });
    const data = await res.json();
    if (!res.ok) return showAdminUserAlert(data.error || 'Role update failed', false);
    showAdminUserAlert(`Updated '@${userId}' role to ${data.role.toUpperCase()}.`, true);
    await loadAdminUsers();
}

export function openResetModal(userId) {
    document.getElementById('resetTargetUserId').value = userId;
    document.getElementById('resetModalSubtitle').textContent = `Set a new password for @${userId} (user will be required to change it at next login)`;
    document.getElementById('resetNewPassword').value = '';
    document.getElementById('resetModalError').classList.add('hidden');
    window.renderContextualPwMeter?.('resetNewPassword', 'resetPwMeter', { userId });
    document.getElementById('adminResetModal').classList.remove('hidden');
}

export function closeResetModal() {
    document.getElementById('adminResetModal').classList.add('hidden');
}

export async function submitAdminPasswordReset(e) {
    e.preventDefault();
    const userId = document.getElementById('resetTargetUserId').value;
    const new_password = document.getElementById('resetNewPassword').value;
    const errEl = document.getElementById('resetModalError');
    const btn = document.getElementById('btnSubmitResetModal');
    errEl.classList.add('hidden');
    btn.disabled = true;
    btn.textContent = 'Re-Encrypting...';
    try {
        const res = await apiFetch(`/api/admin/users/${encodeURIComponent(userId)}/reset-password`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ new_password })
        });
        const data = await res.json();
        if (!res.ok) throw new Error(data.error || 'Password reset failed');
        closeResetModal();
        showAdminUserAlert(data.message, true);
    } catch (err) {
        errEl.textContent = err.message;
        errEl.classList.remove('hidden');
    } finally {
        btn.disabled = false;
        btn.textContent = 'Reset & Re-Encrypt Vault';
    }
}

export async function deleteUserAccount(userId) {
    if (!confirm(`Permanently delete '@${userId}' and their encrypted portfolio database? This cannot be undone.`)) return;
    const res = await apiFetch(`/api/admin/users/${encodeURIComponent(userId)}`, { method: 'DELETE' });
    const data = await res.json();
    if (!res.ok) return showAdminUserAlert(data.error || 'Delete failed', false);
    showAdminUserAlert(data.message, true);
    await loadAdminUsers();
}
export async function loadSyncHealth() {
    const btn = document.getElementById('btnRefreshHealth');
    setButtonBusy(btn, true, 'Refreshing...', 'Refresh Health');
    try {
        const res = await apiFetch('/api/health/sync');
        if (!res.ok) return;
        const h = await res.json();

    document.getElementById('syncHealthKpis').innerHTML = `
      <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Latest NAV Date</span><b class="text-blue-400">${escHtml(h.latest_nav_date || 'None')}</b></div>
      <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Active Schemes</span><b class="text-emerald-400">${h.active_schemes.toLocaleString()}</b></div>
      <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Reactivated</span><b class="text-cyan-400">${h.reactivated_schemes.toLocaleString()}</b></div>
      <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Closed (&gt;100d)</span><b class="text-slate-300">${h.closed_schemes.toLocaleString()}</b></div>
      <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Total NAV Rows</span><b>${h.total_nav_rows.toLocaleString()}</b></div>
    `;

    const staleBox = document.getElementById('staleSchemesBox');
    if (h.stale_portfolio_schemes && h.stale_portfolio_schemes.length > 0) {
        const items = h.stale_portfolio_schemes.map(s =>
            `<div>• <b>${escHtml(s.fund_name)}</b> (${escHtml(s.isin)}) — Status: <code>${escHtml(s.status)}</code>, Latest NAV: <b>${escHtml(s.latest_nav_date || 'None')}</b></div>`
        ).join('');
        staleBox.innerHTML = `<div class="font-semibold text-amber-300">Held Scheme NAV Alerts (${h.stale_portfolio_schemes.length}):</div>${items}`;
        staleBox.classList.remove('hidden');
    } else {
        staleBox.classList.add('hidden');
    }

    document.getElementById('syncRunsTableBody').innerHTML = (h.recent_runs || []).map(r => {
        const badgeClass = r.status === 'success'
            ? 'bg-emerald-500/15 text-emerald-400'
            : (r.status === 'failed' ? 'bg-red-500/15 text-red-400' : 'bg-blue-500/15 text-blue-400');
        return `<tr>
          <td class="px-3 py-2 font-mono text-[11px]">${escHtml(r.trigger_type)}</td>
          <td class="px-3 py-2">${escHtml(r.from_date || '-')} → ${escHtml(r.to_date || '-')}</td>
          <td class="px-3 py-2">${r.rows_parsed.toLocaleString()} / <span class="text-emerald-400">+${r.rows_inserted.toLocaleString()}</span> / <span class="text-amber-300">~${r.rows_updated.toLocaleString()}</span></td>
          <td class="px-3 py-2"><span class="px-2 py-0.5 rounded text-[10px] font-semibold ${badgeClass}">${escHtml(r.status)}</span></td>
          <td class="px-3 py-2 text-slate-400">${escHtml(formatUtcToLocal(r.started_at))}</td>
        </tr>`;
    }).join('');
    } finally {
        setButtonBusy(btn, false, '', 'Refresh Health');
    }
}

export async function triggerManualBackfill(mode) {
    const statusBox = document.getElementById('backfillStatusBox');
    const btns = ['btnAutoSweep', 'btnExactFetch', 'btnRangeFetch'].map(id => document.getElementById(id));
    let payload = {};
    if (mode === 'exact') {
        const exact_date = document.getElementById('bfExactDate').value;
        if (!exact_date) return alert('Please select an exact date first.');
        payload = { exact_date };
    } else if (mode === 'range') {
        const from_date = document.getElementById('bfFromDate').value;
        const to_date = document.getElementById('bfToDate').value;
        if (!from_date) return alert('Please select a From Date.');
        payload = to_date ? { from_date, to_date } : { from_date };
    }
    const activeBtn = mode === 'exact' ? btns[1] : (mode === 'range' ? btns[2] : btns[0]);
    btns.forEach(b => { if (b) b.disabled = true; });
    setButtonBusy(activeBtn, true, 'Syncing AMFI...');
    showBoxSpinner(statusBox, 'Running AMFI NAV sync/backfill... This may take a moment for multi-month ranges.');
    try {
        const res = await apiFetch('/api/sync/backfill', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload)
        });
        const data = await res.json();
        if (!res.ok) throw new Error(data.error || 'Backfill failed');
        statusBox.className = 'rounded-xl p-3 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        statusBox.textContent = data.message;
        await loadSyncHealth();
        await loadDashboard();
    } catch (err) {
        statusBox.className = 'rounded-xl p-3 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        statusBox.textContent = err.message;
    } finally {
        setButtonBusy(activeBtn, false);
        btns.forEach(b => { if (b) b.disabled = false; });
    }
}

export async function runMaintenanceFix(action) {
    const msgBox = document.getElementById('maintFixMsg');
    const maintBtns = Array.from(document.querySelectorAll('[data-maint-btn]'));
    maintBtns.forEach(b => { b.disabled = true; b.classList.add('opacity-60', 'cursor-not-allowed'); });
    showBoxSpinner(msgBox, `Running ${action.replace('_', ' ')}... Please wait.`);
    try {
        const res = await apiFetch('/api/admin/maintenance/action', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ action })
        });
        const rawText = await res.text();
        let data = {};
        try { data = JSON.parse(rawText); } catch {
            if (res.status === 524 || res.status === 504) {
                throw new Error('Proxy timed out (100s), but the database operation continues finishing in the background.');
            }
            throw new Error(`Server returned HTTP ${res.status}`);
        }
        if (!res.ok) throw new Error(data.error || 'Maintenance fix failed');
        msgBox.className = 'rounded-xl p-3 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        msgBox.textContent = data.message;
        await loadSyncHealth();
        await loadDashboard();
    } catch (err) {
        msgBox.className = 'rounded-xl p-3 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        msgBox.textContent = err.message;
    } finally {
        maintBtns.forEach(b => { b.disabled = false; b.classList.remove('opacity-60', 'cursor-not-allowed'); });
    }
}

export function applySqlPreset(val) {
    if (!val) return;
    const sepIdx = val.indexOf('|');
    if (sepIdx === -1) return;
    document.getElementById('sqlTargetDb').value = val.slice(0, sepIdx);
    document.getElementById('sqlQueryInput').value = val.slice(sepIdx + 1);
}

export async function executeAdminSql() {
    const target_db = document.getElementById('sqlTargetDb').value;
    const sql = document.getElementById('sqlQueryInput').value.trim();
    const errBox = document.getElementById('sqlErrorBox');
    const resWrap = document.getElementById('sqlResultWrap');
    const metaEl = document.getElementById('sqlExecMeta');
    const btn = document.getElementById('btnRunSql');
    if (!sql) return;
    errBox.classList.add('hidden');
    resWrap.classList.add('hidden');
    setButtonBusy(btn, true, 'Running SQL...', 'Execute SQL');
    try {
        const res = await apiFetch('/api/admin/maintenance/sql', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ target_db, sql })
        });
        const data = await res.json();
        if (!res.ok) throw new Error(data.error || 'SQL execution failed');
        metaEl.textContent = `[${data.target_db}] ${data.message}`;
        if (data.is_query && data.columns.length > 0) {
            document.getElementById('sqlResultHead').innerHTML = `<tr>${data.columns.map(c => `<th class="px-3 py-2 whitespace-nowrap">${escHtml(c)}</th>`).join('')}</tr>`;
            document.getElementById('sqlResultBody').innerHTML = data.rows.map(row =>
                `<tr>${row.map(cell => `<td class="px-3 py-1.5 whitespace-nowrap">${cell === null ? '<span class="text-slate-500">NULL</span>' : escHtml(typeof cell === 'object' ? JSON.stringify(cell) : cell)}</td>`).join('')}</tr>`
            ).join('');
            resWrap.classList.remove('hidden');
        }
    } catch (err) {
        errBox.textContent = err.message;
        errBox.classList.remove('hidden');
        metaEl.textContent = 'Query failed';
    } finally {
        setButtonBusy(btn, false, '', 'Execute SQL');
    }
}

export async function loadRuntimeLogLevel() {
    syncFrontendLogButtons(localStorage.getItem('mf_log_level') || 'debug');
    const res = await apiFetch('/api/admin/log-level');
    if (!res.ok) return;
    const data = await res.json();
    const badge = document.getElementById('activeLogBadge');
    const input = document.getElementById('customRustLogInput');
    if (badge) badge.textContent = data.filter;
    if (input) input.value = data.filter;
}

export async function applyBackendLogLevel(filter) {
    const msg = document.getElementById('logLevelStatusMsg');
    if (!filter || !filter.trim()) return;
    const res = await apiFetch('/api/admin/log-level', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ filter: filter.trim() })
    });
    const data = await res.json();
    if (!res.ok) {
        msg.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        msg.textContent = data.error || 'Failed updating log filter';
        msg.classList.remove('hidden');
        return;
    }
    document.getElementById('activeLogBadge').textContent = data.filter;
    document.getElementById('customRustLogInput').value = data.filter;
    msg.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
    msg.textContent = `Backend log filter hot-reloaded to: ${data.filter}`;
    msg.classList.remove('hidden');
}

function syncFrontendLogButtons(activeLvl) {
    document.querySelectorAll('.fe-lvl-btn').forEach(btn => {
        const isActive = btn.dataset.feLvl === activeLvl;
        btn.className = isActive
            ? 'fe-lvl-btn px-2.5 py-1 rounded-lg border border-blue-500 bg-blue-600 text-white font-semibold'
            : 'fe-lvl-btn px-2.5 py-1 rounded-lg border border-border bg-card text-slate-300 hover:text-white font-semibold';
    });
}

export function setFrontendLogLevel(lvl) {
    localStorage.setItem('mf_log_level', lvl);
    syncFrontendLogButtons(lvl);
    mfLog.info('Diagnostics', `Frontend console log level set to ${lvl.toUpperCase()}`);
}

export async function loadAdminFeatureFlags() {
    const [camsRes, regRes, browserRes] = await Promise.all([
        apiFetch('/api/cams-auto/admin/feature').catch(() => null),
        apiFetch('/api/admin/auth/registration').catch(() => null),
        apiFetch('/api/browser/admin/feature').catch(() => null),
    ]);
    if (camsRes?.ok) {
        const d = await camsRes.json();
        const chk = document.getElementById('featCamsAutoToggle');
        if (chk) { chk.checked = Boolean(d.enabled); chk.disabled = Boolean(d.env_locked); }
        const lbl = document.getElementById('featCamsAutoLabel');
        if (lbl) lbl.textContent = d.enabled ? 'Enabled' : 'Disabled';
        document.getElementById('featCamsEnvBadge')?.classList.toggle('hidden', !d.env_locked);
    }
    if (regRes?.ok) {
        const r = await regRes.json();
        const rChk = document.getElementById('featRegToggle');
        if (rChk) { rChk.checked = Boolean(r.enabled); rChk.disabled = Boolean(r.env_locked); }
        const rLbl = document.getElementById('featRegLabel');
        if (rLbl) rLbl.textContent = r.enabled ? 'Enabled' : 'Disabled';
        document.getElementById('featRegEnvBadge')?.classList.toggle('hidden', !r.env_locked);
    }
    if (browserRes?.ok) {
        const b = await browserRes.json();
        const bChk = document.getElementById('featBrowserAutoToggle');
        if (bChk) { bChk.checked = Boolean(b.enabled); bChk.disabled = Boolean(b.env_locked); }
        const bLbl = document.getElementById('featBrowserAutoLabel');
        if (bLbl) bLbl.textContent = b.enabled ? 'Enabled' : 'Disabled';
        document.getElementById('featBrowserEnvBadge')?.classList.toggle('hidden', !b.env_locked);
        const mBadge = document.getElementById('featBrowserModeBadge');
        if (mBadge) {
            mBadge.textContent = `BROWSER_MODE=${b.mode || 'none'}`;
            mBadge.classList.toggle('hidden', Boolean(b.backend_configured));
        }
    }
}

export async function toggleRegistrationFeatureFlag(enabled) {
    const msg = document.getElementById('featureFlagsStatusMsg');
    const lbl = document.getElementById('featRegLabel');
    const res = await apiFetch('/api/admin/auth/registration', {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ enabled }),
    });
    if (!res.ok) {
        const data = await res.json().catch(() => ({}));
        if (msg) {
            msg.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
            msg.textContent = data.error || 'Failed updating registration setting';
            msg.classList.remove('hidden');
        }
        await loadAdminFeatureFlags();
        return;
    }
    if (lbl) lbl.textContent = enabled ? 'Enabled' : 'Disabled';
    if (msg) {
        msg.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        msg.textContent = `New user registration ${enabled ? 'enabled' : 'disabled'} server-wide.`;
        msg.classList.remove('hidden');
    }
}

export async function toggleCamsFeatureFlag(enabled) {
    const msg = document.getElementById('featureFlagsStatusMsg');
    const lbl = document.getElementById('featCamsAutoLabel');
    const res = await apiFetch('/api/cams-auto/admin/feature', {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ enabled }),
    });
    if (!res.ok) {
        const err = await res.text();
        if (msg) {
            msg.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
            msg.textContent = err || 'Failed updating feature flag';
            msg.classList.remove('hidden');
        }
        await loadAdminFeatureFlags();
        return;
    }
    if (lbl) lbl.textContent = enabled ? 'Enabled' : 'Disabled';
    if (msg) {
        msg.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        msg.textContent = `Automatic Background CAMS Email Sync ${enabled ? 'enabled' : 'disabled'} server-wide.`;
        msg.classList.remove('hidden');
    }
}

export async function toggleBrowserFeatureFlag(enabled) {
    const msg = document.getElementById('featureFlagsStatusMsg');
    const lbl = document.getElementById('featBrowserAutoLabel');
    const res = await apiFetch('/api/browser/admin/feature', {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ enabled }),
    });
    if (!res.ok) {
        const err = await res.text();
        if (msg) {
            msg.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
            msg.textContent = err || 'Failed updating browser feature flag';
            msg.classList.remove('hidden');
        }
        await loadAdminFeatureFlags();
        return;
    }
    const d = await res.json();
    if (lbl) lbl.textContent = d.enabled ? 'Enabled' : 'Disabled';
    if (msg) {
        msg.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        msg.textContent = d.backend_configured
            ? `Automated CAMS CAS Portal Requests ${d.enabled ? 'enabled' : 'disabled'} server-wide.`
            : `Preference saved (${d.enabled ? 'enabled' : 'disabled'}), but BROWSER_MODE=none at deployment so the button stays hidden until a browser mode is configured.`;
        msg.classList.remove('hidden');
    }
}
