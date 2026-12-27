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

function attachPingPong(el) {
    if (tracked.has(el)) return;
    const mode = el.getAttribute('data-pingpong') || 'alternate';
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
                if (!st.resetAt) {
                    st.pos = max;
                    st.resetAt = ts + 2500;
                } else if (ts >= st.resetAt) {
                    st.pos = 0;
                    st.resetAt = 0;
                    st.holdUntil = ts + 2000;
                } else {
                    st.pos = max;
                }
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
