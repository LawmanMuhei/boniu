(() => {
  if (window !== window.top) return;

  // Keep the player and virtual list in Douyin's own layout, as in PageScripts.cs.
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
  const clean = `#dark #douyin-header,#dark header,#dark #douyin-navigation,
    #dark [data-e2e="douyin-navigation"],#dark [data-e2e="searchbar-input"],
    #dark [data-e2e="searchbar-button"],#dark [data-e2e="im-entry"],
    #dark [data-e2e="something-button"],#dark [class*="danmaku"],#dark [data-e2e="video-info"]
    {display:none!important}
    #dark #douyin-right-container{padding-top:0!important}
    #dark [data-e2e="slideList"]{padding-right:0!important;height:100%!important}`;
  const liveLayout = `#HeaderLayout,#GiftMenuLayout,#BottomLayout,#RightBackgroundLayout,
    #RightPanelLayout{display:none!important}
    #ContainerBackgroundLayout{inset:0!important}
    #ContainerBackgroundLayout,#LeftBackgroundLayout,#PlayerLayout
    {width:100%!important;height:100%!important;max-width:none!important;margin:0!important}
    #PlayerLayout > .__livingPlayer__,#PlayerLayout > .__livingPlayer__ > [data-anchor-id="living-basic-player"]
    {width:100%!important;height:100%!important;max-width:none!important;padding-top:0!important}`;
  const panels = '[data-e2e="comment-list"],[data-e2e="comment-panel"],'
    + '[data-e2e="video-comment"],[class*="commentPanel"],[class*="comment-panel"],'
    + '[class*="CommentPanel"],[class*="commentContainer"]';
  const resume = new Set();
  let revision = -1, visible = true, live = false;
  let misses = 0, liveTimer = 0, healthTimer = 0;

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

  // The feed can open a live overlay without changing the document or its URL.
  // Inspect only the player subtree. Keep periodic DOM work out of the host STA.
  function checkLive(force = false) {
    const player = document.getElementById('PlayerLayout');
    const overlay = player && (player.querySelector(':scope > .__livingPlayer__')
      || player.closest('[data-e2e="living-container"]'));
    const next = location.hostname === 'live.douyin.com' || /^\/live(?:\/|$)/i.test(location.pathname)
      || !!(overlay && overlay.getClientRects().length && getComputedStyle(overlay).visibility !== 'hidden');
    if (next === live && !force) return;
    misses = 0;
    live = next;
    setStyle('__boniuLiveStyle', live ? liveLayout : '');
    window.chrome.webview.postMessage((live ? 'boniu:live:' : 'boniu:feed:') + revision);
  }

  function checkLayout() {
    if (live || document.hidden || !innerWidth || !innerHeight) return;
    let rendering = false;
    for (const video of document.querySelectorAll('video')) {
      const box = video.getBoundingClientRect();
      if (!box.width || !box.height || getComputedStyle(video).visibility === 'hidden') continue;
      rendering = true;
      const width = Math.max(0, Math.min(innerWidth, box.right) - Math.max(0, box.left));
      const height = Math.max(0, Math.min(innerHeight, box.bottom) - Math.max(0, box.top));
      if (width * height >= innerWidth * innerHeight * 0.25) {
        misses = 0;
        return;
      }
    }
    if (!rendering) return;
    for (const panel of document.querySelectorAll(panels)) {
      const box = panel.getBoundingClientRect();
      const style = getComputedStyle(panel);
      if (box.width > 0.25 * innerWidth && box.height > 0.4 * innerHeight
          && style.visibility !== 'hidden' && style.opacity !== '0') {
        misses = 0;
        return;
      }
    }
    if (++misses >= 3) {
      clearInterval(healthTimer);
      setStyle('__boniuPageStyle', '');
      window.chrome.webview.postMessage('boniu:fallback:' + revision);
    }
  }

  for (const event of ['scroll', 'wheel', 'touchmove']) {
    addEventListener(event, () => { misses = 0; }, { capture: true, passive: true });
  }

  function pause(media) {
    if (media.paused || media.ended) return;
    resume.add(media);
    media.pause();
  }
  document.addEventListener('play', event => {
    if (!visible && event.target instanceof HTMLMediaElement) pause(event.target);
  }, true);
  window.chrome.webview.addEventListener('message', event => {
    const [next, shown, cleanMode, left, top, right, fallback] = event.data.split(',');
    if (Number(next) <= revision) return;
    revision = Number(next);
    visible = shown === 'true';
    clearInterval(liveTimer);
    clearInterval(healthTimer);
    for (const media of resume) if (!media.isConnected) resume.delete(media);
    if (!visible) {
      document.querySelectorAll('video,audio').forEach(pause);
      return;
    }
    const immersive = cleanMode === 'true';
    const css = base + (left === 'true' ? leftNav : '') + (top === 'true' ? topBar : '')
      + (right === 'true' ? rightBar : '') + (immersive ? clean : '');
    setStyle('__boniuPageStyle', fallback === 'true' ? '' : css);
    checkLive(true);
    liveTimer = setInterval(checkLive, 500);
    if (immersive) healthTimer = setInterval(checkLayout, 1500);
    // A new hide may arrive while play() is resolving. Never start a manually paused video.
    for (const media of resume) {
      media.play().then(() => {
        if (visible) resume.delete(media);
        else media.pause();
      }).catch(() => {});
    }
  });
})();
