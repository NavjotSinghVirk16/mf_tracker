let authMode = 'login';
let token = localStorage.getItem('mf_token') || '';
let currentUser = { user_id: '', role: 'user', display_name: '', email: '' };
let dashboardData = null;
let holdingsFilter = 'active';
let chartInstance = null;
let chartPeriod = 'ALL';
let selectedIsins = new Set();

const inrFmt = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 2 });
const inrCompact = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', notation: 'compact', maximumFractionDigits: 2 });

function fmtINR(v) { return inrFmt.format(v || 0); }
function signClass(v) { return v > 0 ? 'text-gain' : (v < 0 ? 'text-loss' : 'text-slate-300'); }
function escHtml(s) {
    return String(s ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

async function apiFetch(url, options = {}) {
    const headers = options.headers || {};
    if (token) headers['Authorization'] = `Bearer ${token}`;
    const res = await fetch(url, { ...options, headers });
    if (res.status === 401) {
        logout();
        throw new Error('Session expired');
    }
    return res;
}

function togglePassVisibility(inputId, btn) {
    const el = document.getElementById(inputId);
    if (!el) return;
    const show = el.type === 'password';
    el.type = show ? 'text' : 'password';
    btn.textContent = show ? 'Hide' : 'Show';
}

function updatePasswordStrength() {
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

function setAuthMode(mode) {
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

async function handleAuth(e) {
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
        token = data.token;
        localStorage.setItem('mf_token', token);
        currentUser = { user_id: data.user_id, role: data.role || 'user', display_name: '', email: '' };
        enterApp();
    } catch (err) {
        errBox.textContent = err.message;
        errBox.classList.remove('hidden');
    }
}

async function logout() {
    if (token) {
        fetch('/api/auth/logout', { method: 'POST', headers: { 'Authorization': `Bearer ${token}` } }).catch(() => { });
    }
    token = '';
    currentUser = { user_id: '', role: 'user', display_name: '', email: '' };
    localStorage.removeItem('mf_token');
    document.getElementById('appView').classList.add('hidden');
    document.getElementById('desktopNav').classList.add('hidden');
    document.getElementById('mobileNav').classList.add('hidden');
    document.getElementById('headerActions').classList.add('hidden');
    document.getElementById('headerStatus').classList.add('hidden');
    document.getElementById('authView').classList.remove('hidden');
}

function applyRolePermissions() {
    const isAdmin = currentUser.role === 'admin';
    const roleBadge = document.getElementById('headerRoleBadge');
    roleBadge.textContent = isAdmin ? 'Admin' : 'Standard';
    roleBadge.className = isAdmin
        ? 'hidden sm:inline-flex px-2 py-1 rounded-lg bg-purple-600/20 text-purple-300 border border-purple-500/30 text-[11px] font-semibold uppercase'
        : 'hidden sm:inline-flex px-2 py-1 rounded-lg bg-slate-800 text-slate-300 border border-border text-[11px] font-semibold uppercase';
    document.getElementById('btnSubtabUsers').classList.toggle('hidden', !isAdmin);
    document.getElementById('btnSubtabMaintenance').classList.toggle('hidden', !isAdmin);
}

async function enterApp() {
    document.getElementById('authView').classList.add('hidden');
    document.getElementById('appView').classList.remove('hidden');
    document.getElementById('desktopNav').classList.remove('hidden');
    document.getElementById('mobileNav').classList.remove('hidden');
    document.getElementById('headerActions').classList.remove('hidden');
    document.getElementById('headerStatus').classList.remove('hidden');
    try {
        const meRes = await apiFetch('/api/auth/me');
        if (meRes.ok) {
            const m = await meRes.json();
            currentUser = { user_id: m.user_id, role: m.role || 'user', display_name: m.display_name || '', email: m.email || '' };
        }
    } catch { }
    applyRolePermissions();
    await loadDashboard();
}

function switchTab(tab) {
    ['overview', 'chart', 'tax', 'import', 'settings'].forEach(t => {
        document.getElementById(`section-${t}`).classList.toggle('hidden', t !== tab);
    });
    document.querySelectorAll('.nav-btn').forEach(b => {
        b.className = b.dataset.tab === tab
            ? 'nav-btn px-3 py-1.5 rounded-lg text-xs font-medium bg-card text-blue-400'
            : 'nav-btn px-3 py-1.5 rounded-lg text-xs font-medium text-slate-400 hover:text-white';
    });
    document.querySelectorAll('.mnav-btn').forEach(b => {
        b.className = b.dataset.tab === tab
            ? 'mnav-btn flex flex-col items-center gap-0.5 text-[11px] font-medium text-blue-400'
            : 'mnav-btn flex flex-col items-center gap-0.5 text-[11px] font-medium text-slate-400';
    });
    if (tab === 'chart') {
        loadChartData();
        setTimeout(() => chartInstance && chartInstance.resize(), 80);
    } else if (tab === 'tax') {
        loadCapitalGains();
    } else if (tab === 'settings') {
        switchSettingsSubtab('profile');
    }
}

async function loadDashboard() {
    const res = await apiFetch('/api/dashboard');
    dashboardData = await res.json();

    document.getElementById('kpiCurrent').textContent = fmtINR(dashboardData.overall_current_value);
    document.getElementById('kpiInvested').textContent = fmtINR(dashboardData.overall_invested);
    document.getElementById('kpiActiveCount').textContent = `${dashboardData.funds.length} Active Funds`;

    const todayPct = dashboardData.overall_current_value > 0
        ? (dashboardData.overall_todays_gain / dashboardData.overall_current_value) * 100
        : 0;
    const todayEl = document.getElementById('kpiToday');
    todayEl.textContent = `1D: ${fmtINR(dashboardData.overall_todays_gain)} (${todayPct.toFixed(2)}%)`;
    todayEl.className = `text-xs mt-1 ${signClass(dashboardData.overall_todays_gain)}`;

    const unEl = document.getElementById('kpiUnrealised');
    unEl.textContent = fmtINR(dashboardData.overall_unrealised_gain);
    unEl.className = `text-lg sm:text-xl font-bold mt-1 ${signClass(dashboardData.overall_unrealised_gain)}`;
    const unPct = dashboardData.overall_invested > 0
        ? (dashboardData.overall_unrealised_gain / dashboardData.overall_invested) * 100
        : 0;
    document.getElementById('kpiUnrealisedPct').textContent = `${unPct.toFixed(2)}%`;

    const totEl = document.getElementById('kpiTotalGain');
    totEl.textContent = fmtINR(dashboardData.overall_gain);
    totEl.className = `text-lg sm:text-xl font-bold mt-1 ${signClass(dashboardData.overall_gain)}`;
    document.getElementById('kpiRealised').textContent = `Realised: ${fmtINR(dashboardData.overall_realised_gain)}`;

    const xirrEl = document.getElementById('kpiXirr');
    xirrEl.textContent = `${dashboardData.overall_xirr.toFixed(2)}%`;
    xirrEl.className = `text-lg sm:text-xl font-bold mt-1 ${signClass(dashboardData.overall_xirr)}`;

    renderAllocation(dashboardData.funds, dashboardData.overall_current_value);
    renderHoldings();
}

function renderAllocation(funds, totalVal) {
    const totals = {};
    funds.forEach(f => {
        totals[f.category] = (totals[f.category] || 0) + f.current_value;
    });
    const colors = { Equity: '#3b82f6', Debt: '#10b981', Hybrid: '#f59e0b', Other: '#8b5cf6' };
    const bar = document.getElementById('allocBar');
    const legend = document.getElementById('allocLegend');
    bar.innerHTML = '';
    legend.innerHTML = '';

    Object.entries(totals).sort((a, b) => b[1] - a[1]).forEach(([cat, val]) => {
        const pct = totalVal > 0 ? (val / totalVal) * 100 : 0;
        const col = colors[cat] || '#64748b';
        bar.innerHTML += `<div style="width:${pct}%;background:${col}" title="${cat}: ${pct.toFixed(1)}%"></div>`;
        legend.innerHTML += `<div class="flex items-center gap-1.5"><span class="w-2.5 h-2.5 rounded-full" style="background:${col}"></span><span>${cat}: <b>${pct.toFixed(1)}%</b> (${inrCompact.format(val)})</span></div>`;
    });
}

function setHoldingsFilter(mode) {
    holdingsFilter = mode;
    document.getElementById('btnShowActive').className = mode === 'active'
        ? 'px-3 py-1.5 rounded-lg text-xs font-semibold bg-blue-600 text-white'
        : 'px-3 py-1.5 rounded-lg text-xs font-semibold text-slate-400';
    document.getElementById('btnShowExited').className = mode === 'exited'
        ? 'px-3 py-1.5 rounded-lg text-xs font-semibold bg-blue-600 text-white'
        : 'px-3 py-1.5 rounded-lg text-xs font-semibold text-slate-400';
    renderHoldings();
}

function renderHoldings() {
    if (!dashboardData) return;
    const q = document.getElementById('holdingSearch').value.toLowerCase();
    const list = (holdingsFilter === 'active' ? dashboardData.funds : dashboardData.exited_funds)
        .filter(f => f.fund_name.toLowerCase().includes(q) || f.folio.toLowerCase().includes(q) || f.isin.toLowerCase().includes(q));

    const container = document.getElementById('holdingsContainer');
    if (list.length === 0) {
        container.innerHTML = `<div class="bg-card border border-border rounded-2xl p-6 text-center text-xs text-slate-400">No holdings found. Upload a CAMS/KFintech CAS PDF in the Import tab.</div>`;
        return;
    }

    container.innerHTML = list.map(f => `
        <div class="bg-card hover:bg-cardHover border border-border rounded-2xl p-4 transition">
          <div class="flex items-start justify-between gap-2">
            <div>
              <div class="text-sm font-semibold leading-snug">${f.fund_name}</div>
              <div class="text-[11px] text-slate-400 mt-0.5">Folio: ${f.folio} • ${f.category} • ${f.isin}</div>
            </div>
            <span class="px-2 py-0.5 rounded-md bg-bg border border-border text-xs font-bold ${signClass(f.xirr)}">
              XIRR ${f.xirr.toFixed(1)}%
            </span>
          </div>

          <div class="grid grid-cols-3 sm:grid-cols-5 gap-2 mt-3 pt-3 border-t border-border/70 text-xs">
            <div>
              <span class="text-[10px] text-slate-400 block">${f.is_active ? 'Current Value' : 'Realised Gain'}</span>
              <span class="font-bold">${fmtINR(f.is_active ? f.current_value : f.realised_gain)}</span>
            </div>
            <div>
              <span class="text-[10px] text-slate-400 block">${f.is_active ? 'Invested' : 'Units'}</span>
              <span class="font-medium">${f.is_active ? fmtINR(f.amount_invested) : '0.000'}</span>
            </div>
            <div>
              <span class="text-[10px] text-slate-400 block">Unrealised P&L</span>
              <span class="font-bold ${signClass(f.unrealised_gain)}">${fmtINR(f.unrealised_gain)} (${f.unrealised_gain_pct.toFixed(1)}%)</span>
            </div>
            <div class="hidden sm:block">
              <span class="text-[10px] text-slate-400 block">1D Change</span>
              <span class="font-medium ${signClass(f.todays_gain)}">${fmtINR(f.todays_gain)}</span>
            </div>
            <div class="hidden sm:block">
              <span class="text-[10px] text-slate-400 block">Active Units</span>
              <span class="font-medium">${f.active_units.toFixed(3)}</span>
            </div>
          </div>
        </div>
      `).join('');
}

// =========================================================================
// INTERACTIVE ECHARTS DUAL-AXIS COMBO CHART + QUARTER SLICER
// =========================================================================
function setChartPeriod(p) {
    chartPeriod = p;
    document.querySelectorAll('.period-btn').forEach(b => {
        b.className = b.dataset.period === p
            ? 'period-btn px-2.5 py-1 rounded-lg text-xs font-medium bg-blue-600 text-white'
            : 'period-btn px-2.5 py-1 rounded-lg text-xs font-medium text-slate-400';
    });
    loadChartData();
}

function onChartFilterChange() {
    selectedIsins.clear();
    loadChartData();
}

function toggleChartFund(isin) {
    if (selectedIsins.has(isin)) selectedIsins.delete(isin);
    else selectedIsins.add(isin);
    loadChartData();
}

function clearSelectedChartFunds() {
    selectedIsins.clear();
    loadChartData();
}

async function loadChartData() {
    const params = new URLSearchParams();
    if (chartPeriod && chartPeriod !== 'ALL') params.set('period', chartPeriod);
    const interval = document.getElementById('chartInterval').value;
    if (interval) params.set('interval', interval);
    const cat = document.getElementById('chartCategory').value;
    if (cat) params.set('category', cat);
    const activeOnly = document.getElementById('chartStatus').value;
    if (activeOnly) params.set('active_only', activeOnly);
    if (selectedIsins.size > 0) params.set('isin', Array.from(selectedIsins).join(','));

    const res = await apiFetch(`/api/portfolio-history?${params.toString()}`);
    if (!res.ok) return;
    const data = await res.json();

    document.getElementById('chartUpdateBadge').textContent = data.summary.update_status;
    document.getElementById('chInvested').textContent = fmtINR(data.summary.ending_invested);
    document.getElementById('chValue').textContent = fmtINR(data.summary.ending_value);
    const pnlEl = document.getElementById('chPnl');
    pnlEl.textContent = `${fmtINR(data.summary.ending_profit_loss)} (${data.summary.ending_absolute_gain_pct.toFixed(1)}%)`;
    pnlEl.className = `font-bold ${signClass(data.summary.ending_profit_loss)}`;
    document.getElementById('chXirr').textContent = `${data.summary.ending_xirr.toFixed(2)}%`;

    // Render Multi-Fund Filter Chips (wrapped neatly inside container)
    const uniqueFunds = new Map();
    data.available_funds.forEach(f => {
        if (!uniqueFunds.has(f.isin)) uniqueFunds.set(f.isin, f);
    });
    const chipsEl = document.getElementById('chartFundChips');
    chipsEl.innerHTML = Array.from(uniqueFunds.values()).map(f => {
        const active = selectedIsins.has(f.isin);
        const shortName = f.fund_name.split('-')[0].trim();
        return `<button onclick="toggleChartFund('${f.isin}')"
          title="${f.fund_name}"
          class="max-w-full truncate px-2.5 py-1 rounded-full text-[11px] border transition ${active
                ? 'bg-blue-600/25 border-blue-500 text-blue-300 font-semibold'
                : 'bg-bg border-border text-slate-400 hover:text-white'
            }">${shortName}</button>`;
    }).join('');

    renderComboChart(data.series);
}

function renderComboChart(series) {
    const dom = document.getElementById('performanceChart');
    if (!chartInstance) {
        chartInstance = echarts.init(dom, 'dark');
        window.addEventListener('resize', () => chartInstance && chartInstance.resize());
    }

    const dates = series.map(p => `${p.date} (${p.quarter})`);
    const shortDates = series.map(p => p.date);
    const invested = series.map(p => p.invested_amount);
    const values = series.map(p => p.current_value);
    const dailyChg = series.map(p => ({
        value: p.daily_change,
        itemStyle: { color: p.daily_change >= 0 ? '#4ade80' : '#f87171' }
    }));

    chartInstance.setOption({
        backgroundColor: 'transparent',
        tooltip: {
            trigger: 'axis',
            axisPointer: { type: 'cross' },
            backgroundColor: '#181b23',
            borderColor: '#2a2f3d',
            textStyle: { color: '#e6e9ef', fontSize: 12 },
            formatter: function (params) {
                const idx = params[0].dataIndex;
                const pt = series[idx];
                return `
              <div style="font-weight:700;margin-bottom:4px">${pt.date} <span style="color:#94a3b8">(${pt.quarter})</span></div>
              <div>Current Value: <b style="color:#facc15">${fmtINR(pt.current_value)}</b></div>
              <div>Invested: <b style="color:#60a5fa">${fmtINR(pt.invested_amount)}</b></div>
              <div>Profit / Loss: <b style="color:${pt.profit_loss >= 0 ? '#4ade80' : '#f87171'}">${fmtINR(pt.profit_loss)} (${pt.absolute_gain_pct.toFixed(1)}%)</b></div>
              <div>Period Change: <b style="color:${pt.daily_change >= 0 ? '#4ade80' : '#f87171'}">${fmtINR(pt.daily_change)}</b></div>
              <div>Rolling XIRR: <b>${pt.xirr.toFixed(2)}%</b></div>
            `;
            }
        },
        legend: {
            top: 0,
            textStyle: { color: '#cbd5e1', fontSize: 11 },
            data: ['Daily Change', 'Invested Amount', 'Current Value']
        },
        grid: { left: 54, right: 56, top: 38, bottom: 72 },
        xAxis: {
            type: 'category',
            data: shortDates,
            axisLabel: { color: '#94a3b8', fontSize: 10 }
        },
        yAxis: [
            {
                type: 'value',
                name: 'Daily Δ',
                nameTextStyle: { color: '#94a3b8', fontSize: 10 },
                axisLabel: {
                    color: '#94a3b8',
                    fontSize: 10,
                    formatter: v => inrCompact.format(v)
                },
                splitLine: { lineStyle: { color: '#262b38' } }
            },
            {
                type: 'value',
                name: 'Portfolio',
                nameTextStyle: { color: '#94a3b8', fontSize: 10 },
                axisLabel: {
                    color: '#94a3b8',
                    fontSize: 10,
                    formatter: v => inrCompact.format(v)
                },
                splitLine: { show: false }
            }
        ],
        dataZoom: [
            { type: 'inside', start: 0, end: 100 },
            {
                type: 'slider',
                height: 28,
                bottom: 8,
                borderColor: '#2a2f3d',
                fillerColor: 'rgba(59,130,246,0.22)',
                textStyle: { color: '#94a3b8', fontSize: 10 },
                labelFormatter: idx => dates[idx] || ''
            }
        ],
        series: [
            {
                name: 'Daily Change',
                type: 'bar',
                yAxisIndex: 0,
                data: dailyChg,
                barMaxWidth: 8
            },
            {
                name: 'Invested Amount',
                type: 'line',
                yAxisIndex: 1,
                data: invested,
                showSymbol: false,
                lineStyle: { width: 2, color: '#3b82f6' },
                itemStyle: { color: '#3b82f6' }
            },
            {
                name: 'Current Value',
                type: 'line',
                yAxisIndex: 1,
                data: values,
                showSymbol: false,
                lineStyle: { width: 2.5, color: '#facc15' },
                itemStyle: { color: '#facc15' }
            }
        ]
    }, true);
}

// =========================================================================
// CAPITAL GAINS & SECTION 112A TAX HARVESTING
// =========================================================================
async function loadCapitalGains() {
    const fySelect = document.getElementById('taxFySelect');
    const limit = document.getElementById('taxLimitInput').value || 125000;
    const params = new URLSearchParams({ limit });
    if (fySelect.value) params.set('fy', fySelect.value);

    const res = await apiFetch(`/api/capital-gains?${params.toString()}`);
    if (!res.ok) return;
    const data = await res.json();

    if (fySelect.options.length === 0) {
        fySelect.innerHTML = `<option value="">All FYs</option>` +
            data.available_financial_years.map(fy => `<option value="${fy}">FY ${fy}</option>`).join('');
    }

    const th = data.tax_harvesting;
    document.getElementById('thEligible').textContent = fmtINR(th.total_eligible_unrealised_ltcg);
    document.getElementById('thHeadroom').textContent = fmtINR(th.remaining_exemption_headroom);
    document.getElementById('thRecommended').textContent = fmtINR(th.recommended_harvest_gain);
    document.getElementById('thRedeemVal').textContent = fmtINR(th.recommended_redemption_amount);

    const candEl = document.getElementById('harvestCandidates');
    if (th.candidates.length === 0) {
        candEl.innerHTML = `<div class="bg-bg border border-border rounded-xl p-4 text-xs text-slate-400">No FIFO-safe LTCG harvest candidates available right now.</div>`;
    } else {
        candEl.innerHTML = th.candidates.map(c => `
          <div class="bg-bg border border-border rounded-xl p-3.5 text-xs space-y-2">
            <div class="flex items-start justify-between gap-2">
              <div>
                <div class="font-semibold text-slate-100">${c.fund_name}</div>
                <div class="text-[11px] text-slate-400">Folio: ${c.folio} • Bought ${c.purchase_date} (${c.holding_days}d)</div>
              </div>
              <span class="px-2 py-0.5 rounded bg-emerald-500/15 text-emerald-400 font-semibold">
                +${fmtINR(c.estimated_ltcg_harvested)} LTCG
              </span>
            </div>
            <div class="grid grid-cols-3 gap-2 pt-2 border-t border-border/60">
              <div><span class="text-slate-400 block text-[10px]">Redeem Units</span><b>${c.suggested_redeem_units.toFixed(4)}</b> ${c.is_partial_lot ? '(Partial)' : ''}</div>
              <div><span class="text-slate-400 block text-[10px]">Redeem Value</span><b>${fmtINR(c.redemption_value_of_suggested)}</b></div>
              <div><span class="text-slate-400 block text-[10px]">Cost Basis</span><b>${fmtINR(c.cost_basis_of_suggested)}</b></div>
            </div>
          </div>
        `).join('');
    }

    const s = data.summary;
    document.getElementById('cgSummaryGrid').innerHTML = `
        <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Equity STCG</span><b class="${signClass(s.equity_stcg)}">${fmtINR(s.equity_stcg)}</b></div>
        <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Equity LTCG</span><b class="${signClass(s.equity_ltcg)}">${fmtINR(s.equity_ltcg)}</b></div>
        <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Debt STCG</span><b class="${signClass(s.debt_stcg)}">${fmtINR(s.debt_stcg)}</b></div>
        <div class="bg-bg border border-border rounded-xl p-3"><span class="text-slate-400 block text-[10px]">Debt LTCG</span><b class="${signClass(s.debt_ltcg)}">${fmtINR(s.debt_ltcg)}</b></div>
      `;
}

// =========================================================================
// ACCOUNT PROFILE & VAULT PASSWORD CHANGE
// =========================================================================
async function loadAccountProfile() {
    const res = await apiFetch('/api/auth/profile');
    if (!res.ok) return;
    const data = await res.json();
    const p = data.profile;
    const st = data.portfolio_stats;

    currentUser.role = p.role || currentUser.role;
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
            <div class="font-semibold">${f.amc_name || 'AMC'} — Folio ${f.folio_no}</div>
            <div class="text-[11px] text-slate-400">${f.investor_name || 'Investor'} ${f.pan ? `• PAN: ${f.pan}` : ''}</div>
          </div>
          ${f.kyc_status ? `<span class="px-2 py-0.5 rounded bg-emerald-500/15 text-emerald-400 text-[10px]">${f.kyc_status}</span>` : ''}
        </div>
      `).join('');
}

async function handleSaveProfile(e) {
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
    if (res.ok) {
        msg.className = 'text-xs text-emerald-400';
        msg.textContent = 'Profile saved.';
    } else {
        msg.className = 'text-xs text-red-400';
        msg.textContent = data.error || 'Failed saving profile';
    }
}

async function handleChangePassword(e) {
    e.preventDefault();
    const msg = document.getElementById('pwStatusMsg');
    const btn = document.getElementById('pwSubmitBtn');
    const current_password = document.getElementById('pwCurrent').value;
    const new_password = document.getElementById('pwNew').value;
    const confirm = document.getElementById('pwConfirm').value;

    msg.classList.add('hidden');
    if (new_password !== confirm) {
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
        document.getElementById('pwCurrent').value = '';
        document.getElementById('pwNew').value = '';
        document.getElementById('pwConfirm').value = '';
    } catch (err) {
        msg.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        msg.textContent = err.message;
        msg.classList.remove('hidden');
    } finally {
        btn.disabled = false;
        btn.textContent = 'Update Password & Re-Encrypt DB';
    }
}

// =========================================================================
// EXCEL DOWNLOAD & CAS PDF UPLOAD
// =========================================================================
async function exportExcel() {
    const btn = document.getElementById('btnExportXlsx');
    btn.textContent = 'Generating...';
    try {
        const res = await apiFetch('/api/export/xlsx');
        if (!res.ok) throw new Error('Export failed');
        const blob = await res.blob();
        const url = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = url;
        a.download = `mf_portfolio_ledger_${new Date().toISOString().slice(0, 10)}.xlsx`;
        a.click();
        URL.revokeObjectURL(url);
    } finally {
        btn.innerHTML = '<span>Export .XLSX</span>';
    }
}

async function handleCasUpload(e) {
    e.preventDefault();
    const btn = document.getElementById('casUploadBtn');
    const resBox = document.getElementById('casUploadResult');
    const fileInput = document.getElementById('casFileInput');
    if (!fileInput.files.length) return;

    const formData = new FormData();
    formData.append('file', fileInput.files[0]);
    const pwd = document.getElementById('casPdfPass').value.trim();
    if (pwd) formData.append('password', pwd);

    btn.disabled = true;
    btn.textContent = 'Parsing & Importing...';
    resBox.classList.add('hidden');

    try {
        const res = await apiFetch('/api/cas/upload', { method: 'POST', body: formData });
        const data = await res.json();
        if (!res.ok) throw new Error(data.error || 'CAS upload failed');

        resBox.className = 'rounded-xl p-3.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        resBox.innerHTML = `<b>Import Complete:</b> Parsed ${data.total_parsed} rows (${data.inserted_count} new, ${data.skipped_duplicates} duplicates skipped).`;
        resBox.classList.remove('hidden');
        await loadDashboard();
    } catch (err) {
        resBox.className = 'rounded-xl p-3.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        resBox.textContent = err.message;
        resBox.classList.remove('hidden');
    } finally {
        btn.disabled = false;
        btn.textContent = 'Upload & Reconcile CAS';
    }
}

// =========================================================================
// SETTINGS SUB-NAVIGATION & ADMIN USER MANAGEMENT
// =========================================================================
function switchSettingsSubtab(sub) {
    ['profile', 'users', 'maintenance'].forEach(s => {
        document.getElementById(`subtab-${s}`).classList.toggle('hidden', s !== sub);
    });
    document.querySelectorAll('.subtab-btn').forEach(b => {
        if (b.classList.contains('hidden')) return;
        b.className = b.dataset.subtab === sub
            ? 'subtab-btn px-3.5 py-2 rounded-xl text-xs font-semibold bg-blue-600 text-white'
            : 'subtab-btn px-3.5 py-2 rounded-xl text-xs font-semibold text-slate-400 hover:text-white';
    });
    if (sub === 'profile') loadAccountProfile();
    else if (sub === 'users') loadAdminUsers();
    else if (sub === 'maintenance') loadSyncHealth();
}

function formatBytes(bytes) {
    if (!bytes) return '0 B';
    const units = ['B', 'KB', 'MB', 'GB'];
    let idx = 0, val = bytes;
    while (val >= 1024 && idx < units.length - 1) { val /= 1024; idx++; }
    return `${val.toFixed(1)} ${units[idx]}`;
}

async function loadAdminUsers() {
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
        const isSelf = u.user_id === currentUser.user_id;
        const isAdmin = u.role === 'admin';
        const nextRole = isAdmin ? 'user' : 'admin';
        return `<div class="bg-bg border border-border rounded-xl p-3.5 flex flex-wrap items-center justify-between gap-3 text-xs">
          <div class="space-y-0.5">
            <div class="flex items-center gap-2">
              <span class="font-bold text-slate-100">${escHtml(u.display_name || u.user_id)}</span>
              <span class="text-slate-400">@${escHtml(u.user_id)}</span>
              <span class="px-2 py-0.5 rounded text-[10px] font-bold uppercase ${isAdmin ? 'bg-purple-500/20 text-purple-300 border border-purple-500/30' : 'bg-slate-800 text-slate-300'}">${escHtml(u.role)}</span>
              ${isSelf ? '<span class="px-1.5 py-0.5 rounded bg-blue-500/20 text-blue-300 text-[10px]">You</span>' : ''}
            </div>
            <div class="text-[11px] text-slate-400">${u.email ? escHtml(u.email) + ' • ' : ''}Vault Size: <b>${formatBytes(u.db_size_bytes)}</b> • Joined: ${escHtml(u.created_at)}</div>
          </div>
          <div class="flex flex-wrap items-center gap-1.5">
            <button type="button" onclick="toggleUserRole('${escHtml(u.user_id)}', '${nextRole}')" class="px-2.5 py-1.5 rounded-lg bg-card hover:bg-cardHover border border-border text-[11px] font-medium">${isAdmin ? 'Make Standard User' : 'Promote to Admin'}</button>
            <button type="button" onclick="openResetModal('${escHtml(u.user_id)}')" class="px-2.5 py-1.5 rounded-lg bg-amber-600/20 hover:bg-amber-600/30 text-amber-300 border border-amber-500/30 text-[11px] font-medium">Reset Password</button>
            ${!isSelf ? `<button type="button" onclick="deleteUserAccount('${escHtml(u.user_id)}')" class="px-2.5 py-1.5 rounded-lg bg-red-600/20 hover:bg-red-600/30 text-red-300 border border-red-500/30 text-[11px] font-medium">Delete</button>` : ''}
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

async function toggleUserRole(userId, newRole) {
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

function openResetModal(userId) {
    document.getElementById('resetTargetUserId').value = userId;
    document.getElementById('resetModalSubtitle').textContent = `Set a new password for @${userId}`;
    document.getElementById('resetNewPassword').value = '';
    document.getElementById('resetModalError').classList.add('hidden');
    document.getElementById('adminResetModal').classList.remove('hidden');
}

function closeResetModal() {
    document.getElementById('adminResetModal').classList.add('hidden');
}

async function submitAdminPasswordReset(e) {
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

async function deleteUserAccount(userId) {
    if (!confirm(`Permanently delete '@${userId}' and their encrypted portfolio database? This cannot be undone.`)) return;
    const res = await apiFetch(`/api/admin/users/${encodeURIComponent(userId)}`, { method: 'DELETE' });
    const data = await res.json();
    if (!res.ok) return showAdminUserAlert(data.error || 'Delete failed', false);
    showAdminUserAlert(data.message, true);
    await loadAdminUsers();
}

// =========================================================================
// ADMIN DB MAINTENANCE, MANUAL NAV FETCH & AUTO-SWEEP
// =========================================================================
async function loadSyncHealth() {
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
        staleBox.innerHTML = `<div class="font-semibold text-amber-300">Held Scheme NAV Alerts (${h.stale_portfolio_schemes.length}):</div>` +
            h.stale_portfolio_schemes.map(s =>
                `<div>• <b>${escHtml(s.fund_name)}</b> (${escHtml(s.isin)}) — Status: <code>${escHtml(s.status)}</code>, Latest NAV: <b>${escHtml(s.latest_nav_date || 'None')}</b></div>`
            ).join('');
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
          <td class="px-3 py-2 text-slate-400">${escHtml(r.started_at)}</td>
        </tr>`;
    }).join('');
}

async function triggerManualBackfill(mode) {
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

    btns.forEach(b => b.disabled = true);
    statusBox.className = 'rounded-xl p-3 text-xs border bg-blue-950/40 border-blue-700/50 text-blue-200';
    statusBox.textContent = 'Running AMFI NAV sync/backfill... This may take a moment for multi-month ranges.';
    statusBox.classList.remove('hidden');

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
        btns.forEach(b => b.disabled = false);
    }
}

async function runMaintenanceFix(action) {
    const msgBox = document.getElementById('maintFixMsg');
    msgBox.className = 'rounded-xl p-3 text-xs border bg-blue-950/40 border-blue-700/50 text-blue-200';
    msgBox.textContent = `Running ${action}...`;
    msgBox.classList.remove('hidden');

    try {
        const res = await apiFetch('/api/admin/maintenance/action', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ action })
        });
        const data = await res.json();
        if (!res.ok) throw new Error(data.error || 'Maintenance fix failed');
        msgBox.className = 'rounded-xl p-3 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        msgBox.textContent = data.message;
        await loadSyncHealth();
        await loadDashboard();
    } catch (err) {
        msgBox.className = 'rounded-xl p-3 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        msgBox.textContent = err.message;
    }
}

function applySqlPreset(val) {
    if (!val) return;
    const sepIdx = val.indexOf('|');
    if (sepIdx === -1) return;
    document.getElementById('sqlTargetDb').value = val.slice(0, sepIdx);
    document.getElementById('sqlQueryInput').value = val.slice(sepIdx + 1);
}

async function executeAdminSql() {
    const target_db = document.getElementById('sqlTargetDb').value;
    const sql = document.getElementById('sqlQueryInput').value.trim();
    const errBox = document.getElementById('sqlErrorBox');
    const resWrap = document.getElementById('sqlResultWrap');
    const metaEl = document.getElementById('sqlExecMeta');
    const btn = document.getElementById('btnRunSql');

    if (!sql) return;
    errBox.classList.add('hidden');
    resWrap.classList.add('hidden');
    btn.disabled = true;
    btn.textContent = 'Running...';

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
            document.getElementById('sqlResultHead').innerHTML =
                `<tr>${data.columns.map(c => `<th class="px-3 py-2">${escHtml(c)}</th>`).join('')}</tr>`;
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
        btn.disabled = false;
        btn.textContent = 'Execute SQL';
    }
}

// Boot: verify existing session token
(async function init() {
    if (!token) return;
    try {
        const res = await apiFetch('/api/auth/me');
        if (res.ok) enterApp();
        else logout();
    } catch {
        logout();
    }
})();