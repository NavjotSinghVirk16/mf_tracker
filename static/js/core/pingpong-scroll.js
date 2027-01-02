const tracked = new WeakMap();
let initialized = false;

function updateMask(el, maxScroll) {
    if (maxScroll <= 2) { el.style.maskImage = el.style.webkitMaskImage = ''; return; }
    const x = el.scrollLeft;
    const L = x > 2 ? 'transparent 0, #000 12px' : '#000 0';
    const R = x < maxScroll - 2 ? '#000 calc(100% - 12px), transparent 100%' : '#000 100%';
    const grad = `linear-gradient(to right, ${L}, ${R})`;
    el.style.maskImage = el.style.webkitMaskImage = grad;
}

function attachWiggleScroller(el) {
    const st = { armed: true, running: false, raf: 0, timer: 0 };
    const cancelWiggle = () => {
        clearTimeout(st.timer);
        if (st.raf) { cancelAnimationFrame(st.raf); st.raf = 0; }
        st.running = false;
    };
    const refreshMask = () => updateMask(el, Math.max(0, el.scrollWidth - el.clientWidth));
    ['pointerdown', 'touchstart', 'wheel'].forEach(ev => el.addEventListener(ev, cancelWiggle, { passive: true }));
    el.addEventListener('scroll', refreshMask, { passive: true });

    const triggerWiggle = () => {
        if (!el.isConnected || !st.armed || st.running || el.offsetParent === null) return;
        const max = el.scrollWidth - el.clientWidth;
        refreshMask();
        if (max <= 2) return;
        st.armed = false;
        st.running = true;
        st.timer = setTimeout(() => {
            if (!el.isConnected || !st.running || el.offsetParent === null) { st.running = false; return; }
            const peak = Math.min(44, el.scrollWidth - el.clientWidth);
            if (peak <= 2) { st.running = false; return; }
            const startMs = performance.now();
            const dur = 900;
            const tick = (now) => {
                if (!el.isConnected || !st.running) return;
                const p = Math.min(1, (now - startMs) / dur);
                const ease = p < 0.5 ? Math.sin(p * Math.PI) : Math.sin(p * Math.PI);
                el.scrollLeft = Math.round(peak * ease);
                refreshMask();
                if (p < 1) st.raf = requestAnimationFrame(tick);
                else { el.scrollLeft = 0; st.running = false; st.raf = 0; refreshMask(); }
            };
            st.raf = requestAnimationFrame(tick);
        }, 350);
    };

    if (typeof IntersectionObserver !== 'undefined') {
        const io = new IntersectionObserver((entries) => {
            for (const ent of entries) {
                if (ent.isIntersecting && ent.intersectionRatio >= 0.35) triggerWiggle();
                else if (!ent.isIntersecting) { cancelWiggle(); st.armed = true; }
            }
        }, { threshold: [0, 0.35] });
        io.observe(el);
    } else {
        triggerWiggle();
    }
    tracked.set(el, st);
}

function attachPingPong(el) {
    if (tracked.has(el)) return;
    const mode = el.getAttribute('data-pingpong') || 'alternate';
    if (mode === 'wiggle') { attachWiggleScroller(el); return; }
    const st = { mode, dir: 1, holdUntil: performance.now() + 1500, pausedUntil: 0, lastTs: 0, pos: 0, raf: 0 };
    const pauseManual = () => { st.pausedUntil = performance.now() + 3000; st.lastTs = 0; };
    el.addEventListener('pointerdown', pauseManual, { passive: true });
    el.addEventListener('touchstart', pauseManual, { passive: true });
    el.addEventListener('wheel', pauseManual, { passive: true });
    el.addEventListener('mouseenter', () => { st.hover = true; });
    el.addEventListener('mouseleave', () => { st.hover = false; st.lastTs = 0; });

    const step = (ts) => {
        if (!el.isConnected) return;
        const max = el.scrollWidth - el.clientWidth;
        if (max <= 2 || el.offsetParent === null) {
            el.scrollLeft = 0; st.pos = 0; st.dir = 1; st.lastTs = 0;
            updateMask(el, 0);
            st.raf = requestAnimationFrame(step);
            return;
        }
        updateMask(el, max);
        if (st.hover || ts < st.pausedUntil || ts < st.holdUntil) {
            st.pos = el.scrollLeft; st.lastTs = ts;
            st.raf = requestAnimationFrame(step);
            return;
        }
        const dt = st.lastTs ? Math.min((ts - st.lastTs) / 1000, 0.1) : 0;
        st.lastTs = ts;
        const speed = Math.max(22, max / 4);
        st.pos += st.dir * speed * dt;
        if (st.pos >= max) {
            if (st.mode === 'reset') {
                if (!st.resetAt) { st.pos = max; st.resetAt = ts + 2500; }
                else if (ts >= st.resetAt) { st.pos = 0; st.resetAt = 0; st.holdUntil = ts + 2000; }
                else { st.pos = max; }
            } else {
                st.pos = max; st.dir = -1; st.holdUntil = ts + 1500;
            }
        } else if (st.pos <= 0) {
            st.pos = 0; st.dir = 1; st.holdUntil = ts + 1500;
        }
        el.scrollLeft = st.pos;
        st.raf = requestAnimationFrame(step);
    };
    st.raf = requestAnimationFrame(step);
    tracked.set(el, st);
}

export function scanPingPongElements(root = document) {
    root.querySelectorAll('[data-pingpong]').forEach(attachPingPong);
}

export function initPingPongScroller() {
    if (initialized) return;
    initialized = true;
    scanPingPongElements();
    const obs = new MutationObserver(() => scanPingPongElements());
    obs.observe(document.body, { childList: true, subtree: true });
}
