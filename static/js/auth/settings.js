import { apiFetch, state, escHtml, formatUtcToLocal, showAppToast } from '../core/index.js';
import { startLiveSync, stopLiveSync } from '../live-sync.js';

export function syncHeaderUserDisplay() {
    const label = (state.user?.display_name || '').trim() || (state.user?.user_id ? `@${state.user.user_id}` : 'Profile');
    const hdrName = document.getElementById('headerUserName');
    if (hdrName) hdrName.textContent = label;
    const mobName = document.getElementById('mobileActionUserName');
    if (mobName) mobName.textContent = label;
}

export function applyRolePermissions() {
    const isAdmin = state.user.role === 'admin';
    syncHeaderUserDisplay();
    document.getElementById('btnSubtabUsers')?.classList.toggle('hidden', !isAdmin);
    document.getElementById('btnSubtabConfigs')?.classList.toggle('hidden', !isAdmin);
    document.getElementById('btnSubtabMaintenance')?.classList.toggle('hidden', !isAdmin);
}

export async function refreshVaultSwitcher() {
    const res = await apiFetch('/api/auth/shares');
    if (!res.ok) return;
    const data = await res.json();
    state.sharedWithMe = data.shared_with_me || [];
    if (state.viewingOwner && !state.sharedWithMe.some(s => s.user_id === state.viewingOwner)) {
        state.viewingOwner = '';
        sessionStorage.removeItem('mf_viewing_owner');
    }
    const optsHtml = `<option value="">My Vault (@${escHtml(state.user.user_id)})</option>` +
        state.sharedWithMe.map(s => `<option value="${escHtml(s.user_id)}" ${state.viewingOwner === s.user_id ? 'selected' : ''}>👁️ @${escHtml(s.user_id)} (Read-Only)</option>`).join('');
    ['vaultSwitcherSelect', 'mobileVaultSwitcherSelect'].forEach(id => {
        const el = document.getElementById(id);
        if (el) { el.classList.toggle('hidden', state.sharedWithMe.length === 0); el.innerHTML = optsHtml; }
    });
    document.getElementById('mobileVaultBar')?.classList.toggle('hidden', state.sharedWithMe.length === 0);
    const activeShare = state.sharedWithMe.find(s => s.user_id === state.viewingOwner);
    const ro = Boolean(activeShare);
    const sc = ro ? activeShare.scopes : { can_chart: true, can_tax: true, can_transactions: true, can_export: true };
    document.body?.classList.toggle('ro-vault-theme', ro);
    const mLbl = document.getElementById('mobileVaultBarLabel');
    if (mLbl) {
        mLbl.textContent = ro ? 'Read-Only Vault:' : 'Active Vault:';
        mLbl.className = ro ? 'text-violet-300 font-semibold' : 'text-slate-400 font-medium';
    }
    document.querySelectorAll('[data-tab="import"]').forEach(el => el.classList.toggle('hidden', ro));
    document.getElementById('casReadOnlyNotice')?.classList.toggle('hidden', !ro);
    document.getElementById('casUploadForm')?.classList.toggle('hidden', ro);
    document.getElementById('camsAutoImportCard')?.classList.toggle('hidden', ro);
    document.getElementById('shareStatusMsg')?.classList.add('hidden');
    document.getElementById('reqStatusMsg')?.classList.add('hidden');
    document.querySelectorAll('[data-tab="chart"]').forEach(el => el.classList.toggle('hidden', !sc.can_chart));
    document.querySelectorAll('[data-tab="tax"]').forEach(el => el.classList.toggle('hidden', !sc.can_tax));
    document.querySelectorAll('[data-tab="transactions"]').forEach(el => el.classList.toggle('hidden', !sc.can_transactions));
    document.getElementById('btnExportXlsx')?.classList.toggle('hidden', !sc.can_export);

    cachedOutgoingShares = data.shared_by_me || [];
    cachedIncomingRequests = data.incoming_requests || [];
    const reqWrap = document.getElementById('incomingRequestsWrap');
    const reqList = document.getElementById('incomingRequestsList');
    if (reqWrap && reqList) {
        reqWrap.classList.toggle('hidden', cachedIncomingRequests.length === 0);
        reqList.innerHTML = cachedIncomingRequests.map(r => `<div class="bg-amber-950/30 border border-amber-500/40 rounded-xl p-2.5 flex flex-wrap items-center justify-between gap-2">
            <span><b>@${escHtml(r.user_id)}</b> ${r.display_name ? `(${escHtml(r.display_name)})` : ''} requested view access</span>
            <div class="flex gap-1.5">
              <button type="button" onclick="openApproveShareModal('${escHtml(r.user_id)}')" class="px-2.5 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 text-white font-semibold text-[11px]">Approve</button>
              <button type="button" onclick="declineOrCancelRequest('${escHtml(r.user_id)}')" class="px-2.5 py-1 rounded-lg bg-red-600/20 text-red-300 border border-red-500/30 text-[11px]">Decline</button>
            </div></div>`).join('');
    }
    const outReqEl = document.getElementById('outgoingRequestsList');
    if (outReqEl) {
        outReqEl.innerHTML = (data.outgoing_requests || []).map(r => `<div class="bg-bg border border-border rounded-xl px-3 py-2 flex items-center justify-between">
            <span>Pending request to <b>@${escHtml(r.user_id)}</b></span>
            <button type="button" onclick="declineOrCancelRequest('${escHtml(r.user_id)}')" class="px-2 py-0.5 rounded-lg bg-slate-800 text-slate-300 text-[11px]">Cancel</button></div>`).join('');
    }
    const outEl = document.getElementById('outgoingSharesList');
    if (outEl) {
        const out = cachedOutgoingShares;
        outEl.innerHTML = out.length === 0
            ? `<div class="text-slate-500">No users currently have read-only access to your vault.</div>`
            : out.map(u => {
                const s = u.scopes || {};
                const chk = (k, label) => `<label class="inline-flex items-center gap-2 cursor-pointer select-none"><span class="relative inline-flex items-center"><input type="checkbox" ${s[k] ? 'checked' : ''} onchange="updateShareScope('${escHtml(u.user_id)}','${k}',this.checked)" class="sr-only peer" /><span class="w-8 h-4 bg-slate-700 peer-checked:bg-blue-600 rounded-full transition-colors after:content-[''] after:absolute after:top-0.5 after:left-0.5 after:w-3 after:h-3 after:bg-white after:rounded-full after:transition-transform peer-checked:after:translate-x-4"></span></span><span>${label}</span></label>`;
                return `<div class="bg-bg border border-border rounded-xl p-2.5 space-y-1.5">
                  <div class="flex items-center justify-between">
                    <span><b>@${escHtml(u.user_id)}</b> ${u.display_name ? `(${escHtml(u.display_name)})` : ''}</span>
                    <button type="button" onclick="revokeShareUser('${escHtml(u.user_id)}')" class="px-2 py-0.5 rounded-lg bg-red-600/20 text-red-300 border border-red-500/30 text-[11px]">Revoke</button>
                  </div>
                  <div class="flex flex-wrap gap-3 text-[11px] text-slate-300 pt-1 border-t border-border/50">
                    ${chk('can_chart', 'Chart')}${chk('can_tax', 'Tax')}${chk('can_transactions', 'Transactions')}${chk('can_export', 'Export')}
                  </div></div>`;
            }).join('');
    }
    const inWrap = document.getElementById('incomingSharesWrap');
    const inEl = document.getElementById('incomingSharesList');
    if (inWrap && inEl) {
        inWrap.classList.toggle('hidden', state.sharedWithMe.length === 0);
        inEl.innerHTML = state.sharedWithMe.map(u => `<div class="bg-bg border border-border rounded-xl px-3 py-2 flex items-center justify-between">
            <span><b>@${escHtml(u.user_id)}</b> ${u.display_name ? `(${escHtml(u.display_name)})` : ''}</span>
            <button type="button" onclick="switchViewingVault('${escHtml(u.user_id)}')" class="px-2.5 py-1 rounded-lg bg-blue-600/20 hover:bg-blue-600/30 text-blue-300 border border-blue-500/30 text-[11px]">View Portfolio</button>
        </div>`).join('');
    }
}

export async function loadAccountProfile() {
    const [profRes, statsRes] = await Promise.all([
        apiFetch('/api/auth/profile'),
        apiFetch('/api/portfolio/stats'),
    ]);
    if (!profRes.ok) {
        const aiMsg = document.getElementById('aiAssistantMsg');
        if (aiMsg) {
            aiMsg.className = 'text-xs text-red-400';
            aiMsg.textContent = `Profile API error (HTTP ${profRes.status}) — rebuild release binary if recently updated.`;
        }
        return;
    }
    const p = await profRes.json();
    const st = statsRes.ok ? await statsRes.json() : { total_folios: 0, total_transactions: 0, total_cas_imports: 0, folios: [] };

    state.user.role = p.role || state.user.role;
    state.user.display_name = p.display_name || '';
    applyRolePermissions();
    document.getElementById('accUserIdBadge').textContent = `@${p.user_id}`;
    const accRole = document.getElementById('accRoleBadge');
    if (accRole) accRole.textContent = (p.role || 'user') === 'admin' ? 'Admin' : 'Standard';
    document.getElementById('accDisplayName').value = p.display_name || '';
    document.getElementById('accEmail').value = p.email || '';
    const hitlEl = document.getElementById('accHitlLevel');
    if (hitlEl) hitlEl.value = p.hitl_reversal_level || 'always';
    const retEl = document.getElementById('accReturnMode');
    if (retEl) retEl.value = p.short_horizon_return_mode || 'simple_under_1y';
    const zoomRetEl = document.getElementById('accZoomReturnMode');
    if (zoomRetEl) zoomRetEl.value = p.zoom_return_mode || 'keep_portfolio_mode';
    const zkEl = document.getElementById('accZeroKnowledgeToggle');
    if (zkEl) zkEl.checked = Boolean(p.zero_knowledge_mode);
    syncTimezoneProfileControls(p.preferred_timezone || '');
    const liveEl = document.getElementById('accLiveUpdatesToggle');
    if (liveEl) liveEl.checked = p.live_updates_enabled !== false;
    state.user.live_updates_enabled = p.live_updates_enabled !== false;
    syncAiAssistantCard(p);
    document.getElementById('accMetaDates').textContent = `Created: ${formatUtcToLocal(p.created_at)} • Updated: ${formatUtcToLocal(p.updated_at)}`;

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

    const delBtn = document.getElementById('btnOpenDeleteSelf');
    const soleNote = document.getElementById('soleAdminDeleteNote');
    let isSoleAdmin = false;
    if (state.user.role === 'admin') {
        try {
            const uRes = await apiFetch('/api/admin/users');
            if (uRes.ok) {
                const allUsers = await uRes.json();
                isSoleAdmin = allUsers.filter(u => u.role === 'admin').length <= 1;
            }
        } catch { }
    }
    if (delBtn) delBtn.disabled = isSoleAdmin;
    soleNote?.classList.toggle('hidden', !isSoleAdmin);
    await loadCasIdentityRules();
}

export async function loadCasIdentityRules() {
    const box = document.getElementById('casIdentityRulesList');
    if (!box) return;
    const res = await apiFetch('/api/cas/identity-rules');
    if (!res.ok) return;
    const rules = await res.json();
    box.innerHTML = rules.length === 0
        ? `<div class="text-slate-500">No saved CAS identity trust rules yet.</div>`
        : rules.map(r => `<div class="bg-bg border border-border rounded-xl p-2.5 flex flex-wrap items-center justify-between gap-2">
            <div><div class="font-semibold text-slate-100">${escHtml(r.investor_name || r.rule_key)} ${r.pan ? `(${escHtml(r.pan)})` : ''}</div><div class="text-[11px] text-slate-400">${escHtml(r.investor_email || '')}</div></div>
            <div class="flex items-center gap-1.5">
                <select onchange="updateCasIdentityRulePolicy('${escHtml(r.rule_key)}','${escHtml(r.pan)}','${escHtml(r.investor_name)}','${escHtml(r.investor_email)}',this.value)" style="color-scheme: dark;" class="px-2 py-1 rounded-lg bg-card border border-border text-[11px]">
                    <option value="allow" ${r.policy === 'allow' ? 'selected' : ''}>Allow (Auto-Sync)</option>
                    <option value="pending" ${r.policy === 'pending' ? 'selected' : ''}>Ask Every Time</option>
                    <option value="reject" ${r.policy === 'reject' ? 'selected' : ''}>Reject (Auto-Skip)</option>
                </select>
                <button type="button" onclick="deleteCasIdentityRule('${escHtml(r.rule_key)}')" class="px-2 py-1 rounded-lg bg-red-600/20 text-red-300 border border-red-500/30 text-[11px]">Delete</button>
            </div>
        </div>`).join('');
}

export async function updateCasIdentityRulePolicy(ruleKey, pan, investorName, investorEmail, policy) {
    await apiFetch('/api/cas/identity-rules', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ rule_key: ruleKey, pan, investor_name: investorName, investor_email: investorEmail, policy }),
    });
    showAppToast(`Updated CAS trust rule to ${policy.toUpperCase()}.`, 'info');
    await loadCasIdentityRules();
}

export async function deleteCasIdentityRule(ruleKey) {
    await apiFetch(`/api/cas/identity-rules?rule_key=${encodeURIComponent(ruleKey)}`, { method: 'DELETE' });
    await loadCasIdentityRules();
}

export async function toggleUserLiveUpdates(enabled) {
    const msg = document.getElementById('accProfileMsg');
    const display_name = document.getElementById('accDisplayName')?.value ?? state.user.display_name;
    const email = document.getElementById('accEmail')?.value ?? state.user.email;
    const res = await apiFetch('/api/auth/profile', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ display_name, email, live_updates_enabled: enabled })
    });
    if (!res.ok) return;
    state.user.live_updates_enabled = enabled;
    if (enabled) startLiveSync(); else stopLiveSync();
    if (msg) {
        msg.className = 'text-xs text-emerald-400';
        msg.textContent = enabled ? 'Live UI updates enabled.' : 'Live UI updates paused.';
    }
}

function syncAiAssistantCard(p) {
    const st = p.ai_status || {};
    if (st.copy_prompt_limit) state.uiConfig = { ...state.uiConfig, copy_prompt_limit: st.copy_prompt_limit };
    const pill = document.getElementById('aiAssistantStatusPill');
    if (pill) {
        if (st.source === 'user_key' || p.has_gemini_api_key) {
            pill.textContent = 'Personal Key Active';
            pill.className = 'px-2.5 py-1 rounded-full bg-emerald-500/15 text-emerald-300 border border-emerald-500/35 text-[11px] font-semibold';
        } else if (st.source === 'server_fallback' || st.server_fallback_available) {
            pill.textContent = 'Using Server Key';
            pill.className = 'px-2.5 py-1 rounded-full bg-blue-500/15 text-blue-300 border border-blue-500/35 text-[11px] font-semibold';
        } else {
            pill.textContent = 'Not Configured (Copy/Paste Mode)';
            pill.className = 'px-2.5 py-1 rounded-full bg-slate-800 text-slate-300 border border-border text-[11px] font-semibold';
        }
    }
    const keyIn = document.getElementById('accGeminiKeyInput');
    if (keyIn) {
        keyIn.value = '';
        keyIn.placeholder = p.has_gemini_api_key
            ? '•••••••• (Personal key saved — leave blank to keep)'
            : (st.server_fallback_available ? 'Optional — server fallback key is active' : 'AIza... (paste free Google AI Studio key)');
    }
    document.getElementById('btnClearGeminiKey')?.classList.toggle('hidden', !p.has_gemini_api_key);
    const feats = p.ai_features || {};
    const isinChk = document.getElementById('aiFeatIsinToggle');
    const txChk = document.getElementById('aiFeatTxToggle');
    const taxChk = document.getElementById('aiFeatTaxToggle');
    if (isinChk) isinChk.checked = feats.isin_disambiguation !== false;
    if (txChk) txChk.checked = Boolean(feats.tx_reversal_review);
    if (taxChk) taxChk.checked = Boolean(feats.tax_harvest_insights);
}

export async function handleSaveAiAssistant(e) {
    if (e?.preventDefault) e.preventDefault();
    const msg = document.getElementById('aiAssistantMsg');
    if (msg) {
        msg.className = 'text-xs text-slate-300';
        msg.textContent = 'Saving...';
    }
    try {
        const rawKey = (document.getElementById('accGeminiKeyInput')?.value || '').trim();
        const payload = {
            display_name: document.getElementById('accDisplayName')?.value ?? state.user.display_name ?? '',
            email: document.getElementById('accEmail')?.value ?? state.user.email ?? '',
            gemini_api_key: rawKey || null,
            ai_features: {
                isin_disambiguation: Boolean(document.getElementById('aiFeatIsinToggle')?.checked),
                tx_reversal_review: Boolean(document.getElementById('aiFeatTxToggle')?.checked),
                tax_harvest_insights: Boolean(document.getElementById('aiFeatTaxToggle')?.checked),
            },
        };
        const res = await apiFetch('/api/auth/profile', {
            method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload),
        });
        const data = await res.json().catch(() => ({}));
        if (!res.ok) throw new Error(data.error || `Failed saving AI settings (HTTP ${res.status})`);
        syncAiAssistantCard(data);
        if (msg) {
            msg.className = 'text-xs text-emerald-400';
            msg.textContent = 'Gemini AI Assistant settings saved.';
        }
    } catch (err) {
        if (msg) {
            msg.className = 'text-xs text-red-400';
            msg.textContent = err?.message || 'Failed saving AI settings';
        }
    }
    return false;
}

export async function clearUserGeminiKey() {
    if (!confirm('Remove your personal Gemini API key?')) return;
    const msg = document.getElementById('aiAssistantMsg');
    const res = await apiFetch('/api/auth/profile', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
            display_name: document.getElementById('accDisplayName')?.value ?? state.user.display_name,
            email: document.getElementById('accEmail')?.value ?? state.user.email,
            clear_gemini_api_key: true,
        }),
    });
    const data = await res.json();
    if (res.ok) syncAiAssistantCard(data);
    if (msg) {
        msg.className = res.ok ? 'text-xs text-emerald-400' : 'text-xs text-red-400';
        msg.textContent = res.ok ? 'Personal Gemini API key removed.' : (data.error || 'Failed clearing key');
    }
}

function populateTimezoneSelect(selEl) {
    if (!selEl || selEl.options.length > 0) return;
    let localTz = 'Asia/Kolkata';
    try { localTz = Intl.DateTimeFormat().resolvedOptions().timeZone || localTz; } catch { }
    let zones = ['Asia/Kolkata', 'UTC', 'America/New_York', 'America/Chicago', 'America/Denver', 'America/Los_Angeles', 'Europe/London', 'Europe/Berlin', 'Asia/Dubai', 'Asia/Singapore', 'Asia/Tokyo', 'Australia/Sydney'];
    try {
        if (typeof Intl.supportedValuesOf === 'function') zones = Intl.supportedValuesOf('timeZone');
    } catch { }
    const opts = [`<option value="" class="bg-bg text-slate-100">Auto (Browser Local: ${escHtml(localTz)})</option>`]
        .concat(zones.map(z => `<option value="${escHtml(z)}" class="bg-bg text-slate-100">${escHtml(z)}</option>`));
    selEl.innerHTML = opts.join('');
}

function syncTimezoneProfileControls(prefTz) {
    const sel = document.getElementById('accPreferredTimezone');
    const chk = document.getElementById('accUseLocalTzToggle');
    populateTimezoneSelect(sel);
    const clean = (prefTz || '').trim();
    if (sel) sel.value = clean;
    if (chk) chk.checked = !clean;
    state.user.preferred_timezone = clean;
    localStorage.setItem('mf_preferred_tz', clean);
}

export function onUseLocalTimezoneToggle(useLocal) {
    const sel = document.getElementById('accPreferredTimezone');
    if (useLocal && sel) {
        sel.value = '';
    } else if (!useLocal && sel && !sel.value) {
        let localTz = 'Asia/Kolkata';
        try { localTz = Intl.DateTimeFormat().resolvedOptions().timeZone || localTz; } catch { }
        sel.value = localTz;
    }
}

export function onPreferredTimezoneSelectChange(val) {
    const chk = document.getElementById('accUseLocalTzToggle');
    if (chk) chk.checked = !(val || '').trim();
}

export async function handleSaveProfile(e) {
    e.preventDefault();
    const msg = document.getElementById('accProfileMsg');
    msg.textContent = 'Saving...';
    const display_name = document.getElementById('accDisplayName').value;
    const email = document.getElementById('accEmail').value;
    const live_updates_enabled = document.getElementById('accLiveUpdatesToggle')?.checked ?? true;
    const hitl_reversal_level = document.getElementById('accHitlLevel')?.value || 'always';
    const short_horizon_return_mode = document.getElementById('accReturnMode')?.value || 'simple_under_1y';
    const zoom_return_mode = document.getElementById('accZoomReturnMode')?.value || 'keep_portfolio_mode';
    const zero_knowledge_mode = Boolean(document.getElementById('accZeroKnowledgeToggle')?.checked);
    const preferred_timezone = document.getElementById('accUseLocalTzToggle')?.checked
        ? ''
        : (document.getElementById('accPreferredTimezone')?.value || '');

    const res = await apiFetch('/api/auth/profile', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ display_name, email, live_updates_enabled, hitl_reversal_level, short_horizon_return_mode, zoom_return_mode, zero_knowledge_mode, preferred_timezone })
    });
    const data = await res.json();
    if (res.ok) {
        state.user.display_name = data.display_name || '';
        syncHeaderUserDisplay();
        syncTimezoneProfileControls(data.preferred_timezone || '');
        document.getElementById('accMetaDates').textContent = `Created: ${formatUtcToLocal(data.created_at)} • Updated: ${formatUtcToLocal(data.updated_at)}`;
        if (window.loadDashboard) await window.loadDashboard();
    }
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
        sessionStorage.setItem('mf_auth_notice', data.message || 'Password updated and all sessions signed out. Please sign in with your new password.');
        localStorage.removeItem('mf_token');
        window.location.replace('/');
    } catch (err) {

        msg.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        msg.textContent = err.message;
        msg.classList.remove('hidden');
    } finally {
        btn.disabled = false;
        btn.textContent = 'Update Password & Re-Encrypt DB';
    }
}

let cachedOutgoingShares = [];
let cachedIncomingRequests = [];
let searchTimers = {};

export function onShareSearchInput(val, mode, ddId) {
    clearTimeout(searchTimers[ddId]);
    searchTimers[ddId] = setTimeout(async () => {
        const dd = document.getElementById(ddId);
        if (!dd) return;
        const res = await apiFetch(`/api/auth/users/search?q=${encodeURIComponent(val.trim())}&mode=${mode}`);
        if (!res.ok) return;
        const users = await res.json();
        const targetInput = mode === 'request' ? 'reqOwnerInput' : 'shareViewerInput';
        dd.innerHTML = users.length ? users.map(u => `<button type="button" onclick="pickShareCandidate('${targetInput}','${ddId}','${escHtml(u.user_id)}')"
            class="w-full text-left px-3 py-2 hover:bg-cardHover flex justify-between text-xs"><span class="font-semibold">@${escHtml(u.user_id)}</span><span class="text-slate-400 text-[11px]">${escHtml(u.display_name||'')}</span></button>`).join('')
            : `<div class="px-3 py-2 text-[11px] text-slate-500">No matching users</div>`;
        dd.classList.remove('hidden');
    }, 150);
}
export function pickShareCandidate(inputId, ddId, uid) {
    const el = document.getElementById(inputId); if (el) el.value = uid;
    document.getElementById(ddId)?.classList.add('hidden');
}
if (typeof document !== 'undefined') {
    document.addEventListener('click', (e) => {
        if (!e.target.closest('#shareViewerInput') && !e.target.closest('#shareUserDropdown')) document.getElementById('shareUserDropdown')?.classList.add('hidden');
        if (!e.target.closest('#reqOwnerInput') && !e.target.closest('#reqOwnerDropdown')) document.getElementById('reqOwnerDropdown')?.classList.add('hidden');
    });
}

export async function handleGrantShare(e) {
    e.preventDefault();
    const input = document.getElementById('shareViewerInput');
    const msg = document.getElementById('shareStatusMsg');
    const viewer_user_id = input.value.trim();
    if (!viewer_user_id) return;
    const scopes = {
        can_chart: Boolean(document.getElementById('scChart')?.checked),
        can_tax: Boolean(document.getElementById('scTax')?.checked),
        can_transactions: Boolean(document.getElementById('scTx')?.checked),
        can_export: Boolean(document.getElementById('scExport')?.checked),
    };
    const res = await apiFetch('/api/auth/shares', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ viewer_user_id, scopes }),
    });
    const data = await res.json();
    msg.className = res.ok
        ? 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300'
        : 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
    msg.textContent = res.ok ? `Granted read-only access to @${viewer_user_id}.` : (data.error || 'Failed');
    msg.classList.remove('hidden');
    if (res.ok) { input.value = ''; await refreshVaultSwitcher(); }
}

export async function updateShareScope(viewerId, key, val) {
    const existing = cachedOutgoingShares.find(u => u.user_id === viewerId);
    const scopes = { ...(existing?.scopes || { can_chart: true, can_tax: true, can_transactions: true, can_export: true }), [key]: val };
    const res = await apiFetch('/api/auth/shares', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ viewer_user_id: viewerId, scopes }),
    });
    if (res.ok) await refreshVaultSwitcher();
}

export async function revokeShareUser(viewerId) {
    if (!confirm(`Revoke read-only access for '@${viewerId}'?`)) return;
    const res = await apiFetch(`/api/auth/shares/${encodeURIComponent(viewerId)}`, { method: 'DELETE' });
    if (res.ok) await refreshVaultSwitcher();
}

export async function handleSendViewRequest(e) {
    e.preventDefault();
    const input = document.getElementById('reqOwnerInput'), msg = document.getElementById('reqStatusMsg');
    const scopes = { can_chart: rqScChart.checked, can_tax: rqScTax.checked, can_transactions: rqScTx.checked, can_export: rqScExport.checked };
    const res = await apiFetch('/api/auth/share-requests', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ owner_user_id: input.value.trim(), scopes }) });
    const data = await res.json();
    msg.className = res.ok ? 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300' : 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
    msg.textContent = res.ok ? data.message : (data.error || 'Failed'); msg.classList.remove('hidden');
    if (res.ok) { input.value = ''; await refreshVaultSwitcher(); }
}
export function openApproveShareModal(requesterId) {
    const req = cachedIncomingRequests.find(r => r.user_id === requesterId);
    const sc = req?.scopes || { can_chart: true, can_tax: true, can_transactions: true, can_export: true };
    approveRequesterId.value = requesterId;
    approveModalSubtitle.textContent = `Re-enter your username & password to grant @${requesterId} read-only access.`;
    apScChart.checked = sc.can_chart; apScTax.checked = sc.can_tax; apScTx.checked = sc.can_transactions; apScExport.checked = sc.can_export;
    approveConfirmUser.value = ''; approveConfirmPass.value = ''; approveModalErr.classList.add('hidden');
    approveShareModal.classList.remove('hidden');
}
export function closeApproveShareModal() { approveShareModal.classList.add('hidden'); }
export async function submitApproveShareRequest(e) {
    e.preventDefault();
    const reqId = approveRequesterId.value;
    const scopes = { can_chart: apScChart.checked, can_tax: apScTax.checked, can_transactions: apScTx.checked, can_export: apScExport.checked };
    const res = await apiFetch(`/api/auth/share-requests/${encodeURIComponent(reqId)}/approve`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ username: approveConfirmUser.value.trim(), password: approveConfirmPass.value, scopes }),
    });
    const data = await res.json();
    if (!res.ok) { approveModalErr.textContent = data.error || 'Verification failed'; approveModalErr.classList.remove('hidden'); return; }
    closeApproveShareModal(); await refreshVaultSwitcher();
}
export function openDeleteSelfModal() {
    if (!document.getElementById('deleteSelfModal')) {
        document.body.insertAdjacentHTML('beforeend', `<div id="deleteSelfModal" class="hidden fixed inset-0 z-50 bg-black/75 backdrop-blur-sm flex items-center justify-center p-4"><div class="bg-card border border-red-500/50 rounded-2xl max-w-md w-full p-5 space-y-4 shadow-2xl"><div><h3 class="text-base font-bold text-red-300">⚠️ Permanently Delete Your Account?</h3><p class="text-xs text-slate-300 mt-1 leading-relaxed">All your mutual fund transactions, capital gains history, and encrypted vault files will be <b>erased permanently</b>.</p></div><form onsubmit="submitDeleteSelfAccount(event)" class="space-y-3 text-xs"><div><label class="block text-slate-400 mb-1">Confirm Your Vault Password</label><input id="delSelfPassword" type="password" required autocomplete="current-password" class="w-full px-3 py-2 rounded-xl bg-bg border border-border text-sm" /></div><div><label class="block text-slate-400 mb-1">Type <b>DELETE</b> to confirm</label><input id="delSelfConfirmText" type="text" required pattern="DELETE" placeholder="DELETE" class="w-full px-3 py-2 rounded-xl bg-bg border border-border text-sm font-mono uppercase" /></div><div id="delSelfModalErr" class="hidden text-xs text-red-400 bg-red-950/40 border border-red-800/50 rounded-lg p-2"></div><div class="flex justify-end gap-2 pt-1"><button type="button" onclick="closeDeleteSelfModal()" class="px-3.5 py-2 rounded-xl bg-bg border border-border text-xs text-slate-300">Cancel</button><button type="submit" id="btnConfirmDeleteSelf" class="px-4 py-2 rounded-xl bg-red-600 hover:bg-red-500 font-semibold text-xs text-white">Permanently Delete Account</button></div></form></div></div>`);
    }
    const pEl = document.getElementById('delSelfPassword');
    const cEl = document.getElementById('delSelfConfirmText');
    const eEl = document.getElementById('delSelfModalErr');
    if (pEl) pEl.value = '';
    if (cEl) cEl.value = '';
    eEl?.classList.add('hidden');
    document.getElementById('deleteSelfModal')?.classList.remove('hidden');
}

export function closeDeleteSelfModal() {
    document.getElementById('deleteSelfModal')?.classList.add('hidden');
}

export async function submitDeleteSelfAccount(e) {
    e.preventDefault();
    const errEl = document.getElementById('delSelfModalErr');
    const btn = document.getElementById('btnConfirmDeleteSelf');
    const password = document.getElementById('delSelfPassword')?.value || '';
    const confirmTxt = (document.getElementById('delSelfConfirmText')?.value || '').trim();
    errEl?.classList.add('hidden');
    if (confirmTxt !== 'DELETE') {
        if (errEl) { errEl.textContent = 'Please type DELETE in all caps to confirm.'; errEl.classList.remove('hidden'); }
        return;
    }
    if (btn) { btn.disabled = true; btn.textContent = 'Deleting Account...'; }
    try {
        const res = await apiFetch('/api/auth/account', {
            method: 'DELETE',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ password }),
        });
        const data = await res.json().catch(() => ({}));
        if (!res.ok) throw new Error(data.error || 'Account deletion failed');
        closeDeleteSelfModal();
        if (window.logout) await window.logout();
    } catch (err) {
        if (errEl) { errEl.textContent = err.message; errEl.classList.remove('hidden'); }
    } finally {
        if (btn) { btn.disabled = false; btn.textContent = 'Permanently Delete Account'; }
    }
}

export async function declineOrCancelRequest(userId) {
    if ((await apiFetch(`/api/auth/share-requests/${encodeURIComponent(userId)}`, { method: 'DELETE' })).ok) await refreshVaultSwitcher();
}

export async function loadAboutInfo() {
    const box = document.getElementById('aboutContentContainer');
    if (!box) return;
    const res = await apiFetch('/api/about');
    if (!res.ok) {
        box.innerHTML = `<div class="bg-card border border-border rounded-2xl p-5 text-xs text-red-400">Failed loading application details.</div>`;
        return;
    }
    const d = await res.json();
    const depsHtml = (d.dependencies || []).map(dep => `
        <div class="bg-bg border border-border rounded-xl p-3 flex flex-wrap items-center justify-between gap-2 text-xs">
            <div><div class="font-semibold text-slate-100">${escHtml(dep.name)}</div><div class="text-[11px] text-slate-400">${escHtml(dep.role)}</div></div>
            <span class="px-2 py-0.5 rounded bg-card border border-border font-mono text-[10px] text-slate-300">${escHtml(dep.license)}</span>
        </div>`).join('');
    const discHtml = (d.disclaimers || []).map(txt => `<li>${escHtml(txt)}</li>`).join('');
    box.innerHTML = `
        <div class="bg-card border border-border rounded-2xl p-5 space-y-3">
            <div class="flex flex-wrap items-center justify-between gap-2">
                <div><h2 class="text-base font-bold">${escHtml(d.name)}</h2><p class="text-xs text-slate-400 mt-0.5">${escHtml(d.architecture_summary)}</p></div>
                <div class="flex items-center gap-2"><span class="px-2.5 py-1 rounded-lg bg-blue-600/20 text-blue-300 border border-blue-500/30 font-mono text-xs font-bold">v${escHtml(d.version)}</span><span class="px-2.5 py-1 rounded-lg bg-bg border border-border font-mono text-[11px] text-slate-300">TZ: ${escHtml(d.server_tz)}</span></div>
            </div>
        </div>
        <div class="bg-card border border-border rounded-2xl p-5 space-y-3 text-xs">
            <div class="flex flex-wrap items-center justify-between gap-2">
                <h3 class="text-sm font-bold">License &amp; Open-Source Attributions</h3>
                <span class="px-2 py-0.5 rounded bg-amber-500/15 text-amber-300 border border-amber-500/30 text-[11px] font-semibold">${escHtml(d.license_title)}</span>
            </div>
            <p class="text-slate-200 font-medium">${escHtml(d.copyright)}</p>
            <p class="text-slate-400 leading-relaxed">${escHtml(d.license_summary)}</p>
            <div class="space-y-2 pt-1">${depsHtml}</div>
        </div>
        <div class="bg-card border border-border rounded-2xl p-5 space-y-2.5 text-xs">
            <h3 class="text-sm font-bold text-amber-300">Financial &amp; Tax Calculation Disclaimers</h3>
            <ul class="space-y-2 pl-4 list-disc text-slate-300 leading-relaxed">${discHtml}</ul>
        </div>`;
}
export async function switchViewingVault(ownerId) {
    state.viewingOwner = ownerId || '';
    if (state.viewingOwner) sessionStorage.setItem('mf_viewing_owner', state.viewingOwner);
    else sessionStorage.removeItem('mf_viewing_owner');

    window.closeFundDrawer?.();
    const fySel = document.getElementById('taxFySelect');
    if (fySel) fySel.innerHTML = '';

    await refreshVaultSwitcher();
    if (state.viewingOwner) {
        showAppToast(`Viewing @${state.viewingOwner}'s vault (Read-Only)`, 'info');
    }
    if (window.loadDashboard) await window.loadDashboard();
    const activeTab = document.querySelector('.nav-btn.bg-card')?.dataset.tab || 'overview';
    const tabBtn = document.querySelector(`.nav-btn[data-tab="${activeTab}"]`);
    const targetTab = (tabBtn && !tabBtn.classList.contains('hidden')) ? activeTab : 'overview';
    if (window.switchTab) await window.switchTab(targetTab);
}

