(() => {
  const videos = Array.from(document.querySelectorAll('video'));
  const playing = videos.find(video => {
    const rect = video.getBoundingClientRect();
    return !video.paused && rect.width && rect.height && rect.top < innerHeight && rect.bottom > 0;
  });
  const quality = playing?.getVideoPlaybackQuality();
  const header = document.querySelector('#douyin-header, #dark header');
  const recommend = document.querySelector('[data-e2e="douyin-navigation"] a[href*="recommend"]');
  if (!document.hidden && !playing && recommend && !window.__boniuRecommendTried && document.readyState === 'complete') {
    window.__boniuRecommendTried = true;
    recommend.click();
  }
  return {
    ready: document.readyState === 'complete',
    style: !!document.getElementById('__boniuPageStyle'),
    headerHidden: header ? getComputedStyle(header).display === 'none' : null,
    videos: videos.length,
    recommended: !!window.__boniuRecommendTried,
    mediaReady: videos[0]?.readyState,
    mediaError: videos[0]?.error?.code,
    paused: videos[0]?.paused,
    hidden: document.hidden,
    playing: !!playing,
    runningVideos: videos.filter(video => !video.paused).length,
    width: playing?.videoWidth,
    height: playing?.videoHeight,
    frames: quality?.totalVideoFrames,
    dropped: quality?.droppedVideoFrames,
  };
})();
