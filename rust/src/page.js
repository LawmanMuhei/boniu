(() => {
  if (window !== window.top) return;

  // Keep the player and virtual list in Douyin's own layout.
  const base = `div[aria-label="上一条"],div[aria-label="下一条"],
    [class*="switch-btn"],[class*="switchBtn"],[class*="arrow-left"],
    [class*="arrow-right"],[class*="slideArrow"],[class*="slide-arrow"]
    {display:none!important}`;
  const leftNav = `#douyin-navigation,[data-e2e="douyin-navigation"],[data-e2e="left-sidebar"],
    [class*="SideBar"],[class*="side-bar"],[class*="Navigation"],[class*="leftSidebar"],
    [class*="left-sidebar"]{display:none!important}
    [class*="MainContent"],[class*="main-content"],[class*="ContentLayout"]
    {margin-left:0!important;padding-left:0!important;width:100%!important;max-width:100%!important}`;
  const topBar = `#douyin-header,[data-e2e="searchbar"],header,[data-e2e="top-banner"],
    [class*="Header"]:not([class*="HeaderLayout"]),[class*="header"]:not([class*="player" i]),
    [class*="topBar" i],[class*="top-bar"],[class*="SearchBar"],[class*="search-bar"]
    {display:none!important}
    #douyin-right-container,[class*="MainContent"],[class*="main-content"],
    [class*="ContentLayout"],[class*="FeedContainer"],[class*="feed-container"]
    {margin-top:0!important;padding-top:0!important;height:100%!important}`;
  const rightBar = `[data-e2e="video-sidebar"],[class*="SideToolBar" i],[class*="side-toolbar"],
    [class*="ActionBar"],[class*="action-bar"],[class*="InteractBar"],[class*="interact-bar"],
    [class*="right-bar"],[class*="RightBar"],[class*="video-sidebar"]{display:none!important}`;
  const compact = `#douyin-header,#douyin-navigation,[data-e2e="douyin-navigation"],
    [data-e2e="searchbar-input"],[data-e2e="searchbar-button"],[data-e2e="im-entry"],
    [data-e2e="something-button"],[class*="danmaku"],[data-e2e="video-info"]
    {display:none!important}`;
  const clean = compact + `#dark header{display:none!important}
    #douyin-right-container{padding-top:0!important}
    [data-e2e="slideList"]{padding-right:0!important;height:100%!important}`;
  const liveLayout = `#HeaderLayout,#GiftMenuLayout,#BottomLayout,#RightBackgroundLayout,
    #RightPanelLayout{display:none!important}
    #ContainerBackgroundLayout{inset:0!important}
    #ContainerBackgroundLayout,#LeftBackgroundLayout,#PlayerLayout
    {width:100%!important;height:100%!important;max-width:none!important;margin:0!important}
    #PlayerLayout .__livingPlayer__,#PlayerLayout [data-anchor-id="living-basic-player"],
    [data-e2e="living-container"] [data-anchor-id="living-basic-player"]
    {width:100%!important;height:100%!important;max-width:none!important;padding-top:0!important}`;
  const panels = '[data-e2e="comment-list"],[data-e2e="comment-panel"],'
    + '[data-e2e="video-comment"],[class*="commentPanel" i],[class*="comment-panel"],'
    + '[class*="commentContainer" i]';
  const dialogs = 'dialog[open],[role="dialog"],[aria-modal="true"],[data-e2e="login-modal"],'
    + '[class*="loginModal" i],[class*="login-mask" i],iframe[src*="passport"]';
  const loading = '[aria-busy="true"],[role="progressbar"],[data-e2e="loading"],'
    + '[class*="loading" i],[class*="skeleton" i]';
  const observer = new MutationObserver(scheduleRefresh);
  let revision = -1, shown = true, suspendedMedia = null;
  let pageCss = '', immersive = false, interacting = false;
  let live = null, candidate = null, reportedRevision = -1;
  let refreshTimer = 0, liveTimer = 0, healthTimer = 0;
  let misses = 0, minimal = false, blankSince = null, blankReported = -1;

  function setStyle(id, css) {
    let style = document.getElementById(id);
    if (!css) {
      style?.remove();
      return;
    }
    if (!style) {
      style = document.createElement('style');
      style.id = id;
      (document.head || document.documentElement).appendChild(style);
    }
    if (style.textContent !== css) style.textContent = css;
  }

  function visibleArea(element) {
    const box = element.getBoundingClientRect();
    const width = Math.min(innerWidth, box.right) - Math.max(0, box.left);
    const height = Math.min(innerHeight, box.bottom) - Math.max(0, box.top);
    if (width <= 0 || height <= 0) return 0;
    const style = getComputedStyle(element);
    return style.visibility === 'hidden' || style.opacity === '0' ? 0 : width * height;
  }

  function anyVisible(selectors, minArea = 0) {
    for (const element of document.querySelectorAll(selectors)) {
      if (visibleArea(element) > minArea) return true;
    }
    return false;
  }

  // Observe structural changes near the player, never the chat or the entire feed subtree.
  function detectLive() {
    observer.disconnect();
    if (document.body) observer.observe(document.body, { childList: true });
    const player = document.getElementById('PlayerLayout');
    const overlay = player?.querySelector('.__livingPlayer__')
      || player?.closest('[data-e2e="living-container"]');
    const attributes = { attributeFilter: ['class', 'hidden', 'aria-hidden', 'data-e2e'] };
    if (player) {
      observer.observe(player, { ...attributes, childList: true });
      for (const child of player.children) observer.observe(child, attributes);
    }
    if (overlay && overlay !== player) observer.observe(overlay, attributes);
    return location.hostname === 'live.douyin.com' || /^\/live(?:\/|$)/i.test(location.pathname)
      || !!(overlay && visibleArea(overlay))
      || anyVisible('[data-e2e="living-container"] [data-anchor-id="living-basic-player"]',
        innerWidth * innerHeight * 0.25);
  }

  function refresh(confirm = false) {
    if (suspendedMedia || document.hidden || revision < 0) return;
    const next = detectLive();
    if (next !== candidate) {
      clearTimeout(liveTimer);
      candidate = next;
      if (next !== live) liveTimer = setTimeout(() => refresh(true), 250);
    } else if (confirm && next !== live) {
      live = next;
      reportedRevision = -1;
      misses = 0;
    }
    if (live === next && reportedRevision !== revision) {
      window.chrome.webview.postMessage((live ? 'boniu:live:' : 'boniu:feed:') + revision);
      reportedRevision = revision;
    }

    const dialog = /^\/(?:search|login)(?:\/|$)/i.test(location.pathname)
      || document.activeElement?.matches('[type="search"],[role="searchbox"],[data-e2e="searchbar-input"]')
      || anyVisible(dialogs);
    const comments = !!pageCss && !live && anyVisible(panels, innerWidth * innerHeight * 0.1);
    interacting = dialog || comments;
    // Let Douyin size its own split view when the comments panel is open.
    let css = pageCss;
    if (dialog) css = '';
    else if (comments || minimal) css = immersive ? compact : '';
    setStyle('__boniuPageStyle', css);
    setStyle('__boniuLiveStyle', live && !dialog ? liveLayout : '');
  }

  function scheduleRefresh() {
    if (suspendedMedia || document.hidden || revision < 0 || refreshTimer) return;
    refreshTimer = setTimeout(() => {
      refreshTimer = 0;
      refresh();
    }, 100);
  }

  function checkLayout() {
    if (!immersive || live || interacting || !innerWidth || !innerHeight) {
      misses = 0;
      return;
    }
    let rendering = false;
    for (const video of document.querySelectorAll('video')) {
      const area = visibleArea(video);
      if (area >= innerWidth * innerHeight * 0.25) {
        misses = 0;
        return;
      }
      if (area || (!video.paused && video.readyState >= 2 && video.closest('[data-e2e="feed-active-video"]'))) {
        rendering = true;
      }
    }
    if (!rendering || anyVisible(loading)) {
      misses = 0;
      return;
    }
    if (++misses === 2 && !minimal) {
      // Drop layout overrides first. Never resize the video or change virtual-list spacing.
      minimal = true;
      setStyle('__boniuPageStyle', compact);
      window.dispatchEvent(new Event('resize'));
    } else if (misses >= 3) {
      pageCss = '';
      immersive = false;
      minimal = false;
      setStyle('__boniuPageStyle', '');
      window.chrome.webview.postMessage('boniu:fallback:' + revision);
    }
  }

  function checkBlank() {
    if (blankReported === revision) return;
    if (!innerWidth || !innerHeight || document.readyState !== 'complete' || !document.body
        || interacting || !navigator.onLine || anyVisible('video') || anyVisible('canvas,iframe,img,svg,input,button')
        || document.body.innerText.trim() || anyVisible(loading)) {
      blankSince = null;
      return;
    }
    const now = performance.now();
    if (blankSince === null) blankSince = now;
    if (now - blankSince >= 12000) {
      blankReported = revision;
      window.chrome.webview.postMessage('boniu:blank:' + revision);
    }
  }

  function monitor() {
    if (suspendedMedia || document.hidden) return;
    refresh();
    checkLayout();
    checkBlank();
    healthTimer = setTimeout(monitor, misses ? 1500 : 3000);
  }

  // A hidden autoplay attempt is paused, but only media playing at hide time may resume.
  function syncPlayback(hidden) {
    if (hidden === !!suspendedMedia) return;
    if (hidden) {
      // A virtualized feed can discard the old video while the window is hidden.
      suspendedMedia = new WeakMap();
      for (const media of document.querySelectorAll('video,audio')) {
        if (media.paused || media.ended) continue;
        suspendedMedia.set(media, { source: media.srcObject || media.currentSrc, muted: media.muted });
        media.pause();
      }
      return;
    }
    const previous = suspendedMedia;
    suspendedMedia = null;
    for (const media of document.querySelectorAll('video,audio')) {
      const saved = previous.get(media);
      // A reload can leave currentSrc stale until the queued emptied event runs.
      if (!saved || media.ended || !media.paused
          || media.readyState === HTMLMediaElement.HAVE_NOTHING
          || (media.srcObject || media.currentSrc) !== saved.source) continue;
      if (media.muted !== saved.muted) media.muted = saved.muted;
      // The snapshot is consumed synchronously. Old promises cannot affect the next hide cycle.
      media.play().catch(() => {});
    }
  }

  function syncVisibility() {
    if (revision < 0) return;
    clearTimeout(refreshTimer);
    clearTimeout(liveTimer);
    clearTimeout(healthTimer);
    refreshTimer = 0;
    observer.disconnect();
    candidate = null;
    blankSince = null;
    misses = 0;
    syncPlayback(!shown || document.hidden);
    if (!suspendedMedia) monitor();
  }

  for (const event of ['scroll', 'wheel', 'touchmove']) {
    addEventListener(event, () => { misses = 0; }, { capture: true, passive: true });
  }
  addEventListener('resize', event => {
    if (event.isTrusted) misses = 0;
    scheduleRefresh();
  });
  for (const event of ['popstate', 'hashchange', 'click', 'focusin', 'focusout']) {
    addEventListener(event, scheduleRefresh, true);
  }
  window.navigation?.addEventListener('currententrychange', scheduleRefresh);
  document.addEventListener('visibilitychange', syncVisibility, true);
  document.addEventListener('emptied', event => suspendedMedia?.delete(event.target), true);
  document.addEventListener('play', event => {
    if (suspendedMedia && event.target instanceof HTMLMediaElement) event.target.pause();
    else scheduleRefresh();
  }, true);
  window.chrome.webview.addEventListener('message', event => {
    const [next, visible, cleanMode, left, top, right, fallback] = event.data.split(',');
    if (Number(next) <= revision) return;
    revision = Number(next);
    shown = visible === 'true';
    immersive = cleanMode === 'true' && fallback !== 'true';
    minimal = false;
    pageCss = fallback === 'true' ? '' : base + (left === 'true' ? leftNav : '')
      + (top === 'true' ? topBar : '') + (right === 'true' ? rightBar : '') + (immersive ? clean : '');
    syncVisibility();
  });
})();
