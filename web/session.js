import { codecName, createHevcFallbackTracker, createJitterBufferController, hasMain10HEVC, shouldPreferHdr, setViewerOffer, sortVideoCodecs, supportsEfficientHEVC } from './codec.js';
import { api, getClientId } from './api.js';
import { resolveOfferMaxSize } from './display-mode.js';
import { t } from './i18n.js';
import { inputSender } from './input.js';
import { decodeHostMessage } from './input-sender.js';
import {
  $,
  resetRemoteCursor,
  resolveSlowConnectActions,
  setTouchCursorShape,
} from './overlay.js';
import { createPresentationWatchdog } from './presentation-watchdog.js';
import { readInboundVideoDiag, summarizeRtcStats } from './rtc-stats.js';
import { inspectStudioPCM, prepareStudioPCM, applyAudioLanePolicy, effectiveAudioProfile, createStudioRetirementGuard } from './studio-pcm-session.js';
import { samePCMFormat } from './pcm-audio-wire.js';
import { chooseStudioMic, prepareStudioMic } from './studio-pcm-mic-session.js';

const AUTO_RECONNECT_DELAYS = [250, 500, 1000, 2000, 3500, 5000];
const AUTO_RECONNECT_STEADY_DELAY_MS = 5000;
const AUTO_RECONNECT_MAX_MS = 120000;
const ALLOWED_CURSOR_SHAPES = new Set([
  'default', 'none', 'text', 'pointer', 'ew-resize', 'ns-resize', 'nwse-resize',
  'nesw-resize', 'move', 'wait', 'progress', 'crosshair', 'not-allowed', 'grab', 'grabbing',
]);

export function initSession({
  touchViewer,
  getHost,
  getDisplay,
  getPrefs,
  getOfferFps,
  refreshSound,
  scheduleHide,
  onFirstFrame,
  onDisplayChange,
  onSessionReady,
  getInput,
  getTransfer,
  getOverlay,
  overlay,
}) {
  const ov = () => overlay || getOverlay?.();
  const video = $('screen');
  const stage = $('stage');
  const panel = $('panel');
  let current = null;
  let pendingStudioIntent = null, lastStudioInterruption = null;
  const studioRetirements=createStudioRetirementGuard(api);
  // A retired session can have a pending native start or an ambiguous stop,
  // even when generic video reconnect has already replaced its UI. Hold
  // every exact old ID until authenticated retirement is confirmed.
  async function confirmStudioRetryRetired() {
    await current?.studio?.whenStopped?.();
    return studioRetirements.confirmAll();
  }
  function cancelPendingStudioIntent() {
    pendingStudioIntent?.cancel();pendingStudioIntent=null;
  }
  let studioMicSuppressed = false;
  let lastIceState = 'none';
  let lastConnState = 'none';
  let lastRtcStats = null;
  let version = 0;
  let connectOverlayTimer;
  let autoReconnectTimer = null;
  let disconnectTimer = null;
  let autoReconnectAttempts = 0;
  let autoReconnectStartedAt = 0;
  let pendingReconnect = false;
  let suppressAutoReconnect = false;
  let startupRecoveryAttempts = 0;
  let hevcAutoFallback = false;
  const hevcTracker = createHevcFallbackTracker();
  let foregroundWatchdog = null;
  let pauseResumeTimer = null;
  let pauseResumeAttempts = 0;
  const recordRtcStats = (stats, pc = current?.pc) => {
    const summary = summarizeRtcStats(stats);
    if (summary && (!current || current.pc === pc)) lastRtcStats = summary;
    return summary;
  };
  const snapshotRtcStats = async (pc = current?.pc, timeoutMs = 250) => {
    if (!pc || pc.connectionState === 'closed') return lastRtcStats;
    let timer;
    try {
      const stats = await Promise.race([
        pc.getStats(),
        new Promise((resolve) => { timer = setTimeout(() => resolve(null), timeoutMs); }),
      ]);
      return (stats ? recordRtcStats(stats, pc) : null) || lastRtcStats;
    } catch {
      return lastRtcStats;
    } finally {
      clearTimeout(timer);
    }
  };
  const readSessionVideoDiag = (pc) => readInboundVideoDiag(pc, recordRtcStats);

  const clearConnectOverlay = () => clearTimeout(connectOverlayTimer);
  const setSuppressAutoReconnect = (value) => { suppressAutoReconnect = value; };
  const resetStartupRecovery = () => {
    startupRecoveryAttempts = 0;
    hevcTracker.reset();
  };
  const resetHevcAutoFallback = () => {
    hevcAutoFallback = false;
    hevcTracker.reset();
  };

  function clearAutoReconnect(resetAttempts = false) {
    clearTimeout(autoReconnectTimer);
    autoReconnectTimer = null;
    clearTimeout(disconnectTimer);
    disconnectTimer = null;
    pendingReconnect = false;
    if (resetAttempts) {
      autoReconnectAttempts = 0;
      autoReconnectStartedAt = 0;
    }
  }

  function scheduleAutoReconnect(fallbackMessage) {
    if (ov()?.hostUpdating || suppressAutoReconnect || !getDisplay()) return false;
    clearTimeout(autoReconnectTimer);
    autoReconnectTimer = null;
    clearTimeout(disconnectTimer);
    disconnectTimer = null;
    if (document.visibilityState !== 'visible') {
      pendingReconnect = true;
      return true;
    }
    const now = Date.now();
    if (!autoReconnectStartedAt) autoReconnectStartedAt = now;
    const delay = autoReconnectAttempts < AUTO_RECONNECT_DELAYS.length
      ? AUTO_RECONNECT_DELAYS[autoReconnectAttempts]
      : AUTO_RECONNECT_STEADY_DELAY_MS;
    if (autoReconnectAttempts > 0 && (now - autoReconnectStartedAt) + delay > AUTO_RECONNECT_MAX_MS) {
      clearAutoReconnect(true);
      ov()?.showConnection(t('conn.lost'), true, {
        context: 'Web Viewer reconnect',
        error: fallbackMessage || 'Auto-reconnect exhausted',
      });
      return false;
    }
    autoReconnectAttempts++;
    const host = getHost();
    ov()?.showConnection(host?.name ? t('conn.connectingTo', { name: host.name }) : t('conn.connecting'), false);
    autoReconnectTimer = setTimeout(() => {
      autoReconnectTimer = null;
      if (!ov()?.hostUpdating && !suppressAutoReconnect && getDisplay()) connect();
    }, delay);
    return true;
  }

  function clearFirstFrameWatchdog(session, resetAttempts = false) {
    if (session?.firstFrameTimer) {
      clearTimeout(session.firstFrameTimer);
      session.firstFrameTimer = null;
    }
    if (resetAttempts) {
      startupRecoveryAttempts = 0;
      hevcTracker.reset();
    }
  }

  function retire(session, { pageExit = false, deleteRemote = true } = {}) {
    if (!session) return;
    const id = session.id;
    const hadStudioCapture=Boolean(id&&session.studio?.mayHaveCapture);
    // Record before nulling ID/closing connection, independent of any late
    // stop callback. For page exit retain keepalive behavior; no new local
    // capture can be authorized in this departing document.
    if(hadStudioCapture&&!pageExit)studioRetirements.track(id,deleteRemote);
    session.retiring=true;
    session.syncAudioPolicy?.();
    session.studio?.retire();
    session.studioMic?.retire();
    if (session === current) {
      $('studioMic').hidden = $('studioMicInput').hidden = true;
      $('studioMic').onclick = null;
    }
    session.id = null;
    session.stopInputRecovery?.();
    session.stopJb?.();
    session.stopPresentationWatchdog?.();
    clearFirstFrameWatchdog(session, false);
    session.sendInput?.cancelPending?.();
    if (session === current) {
      ov()?.resetHud();
      clearTimeout(pauseResumeTimer);
      pauseResumeTimer = null;
      pauseResumeAttempts = 0;
      getInput().releaseAll();
      getTransfer?.()?.resetSession?.();
    }
    session.pc.close();
    if (deleteRemote && id && (!hadStudioCapture||pageExit)) {
      const path = '/api/sessions/' + encodeURIComponent(id);
      fetch(path, { method: 'DELETE', keepalive: pageExit }).catch(() => {});
    }
  }
  function stopSession({ deleteRemote = true } = {}) {
    cancelPendingStudioIntent();
    ov()?.clearSlowConnect();
    clearAutoReconnect(true);
    clearFirstFrameWatchdog(current, true);
    clearTimeout(foregroundWatchdog);
    foregroundWatchdog = null;
    clearTimeout(pauseResumeTimer);
    pauseResumeTimer = null;
    pauseResumeAttempts = 0;
    ++version;
    clearTimeout(connectOverlayTimer);
    retire(current, { deleteRemote });
    current = null;
    resetRemoteCursor();
    video.srcObject = null;
    $('sound').disabled = true;
  }
  const retireOnPageHide = () => {
    cancelPendingStudioIntent();++version;
    retire(current, { pageExit: true });
    current = null;
    resetRemoteCursor();
  };

  const tabId = Math.random().toString(36).slice(2);
  const tabChannel = typeof BroadcastChannel === 'function' ? new BroadcastChannel('tailremote.sessions') : null;
  const claimTab = (displayId) => tabChannel?.postMessage({ type: 'claim', tabId, displayId });
  if (tabChannel) {
    tabChannel.onmessage = ({ data }) => {
      if (!data || data.type !== 'claim' || data.tabId === tabId) return;
      const display = getDisplay();
      if (!display || data.displayId !== display.id || !current) return;
      suppressAutoReconnect = true;
      stopSession();
      ov()?.showConnection(t('conn.activeOtherTab'), true);
    };
  }

  const viewerHdr = window.matchMedia?.('(dynamic-range: high)');
  const localCodecs = typeof RTCRtpReceiver !== 'undefined'
    ? RTCRtpReceiver.getCapabilities?.('video')?.codecs || [] : [];
  let main10 = hasMain10HEVC(localCodecs);
  function videoPreferences() {
    const prefs = getPrefs();
    const display = getDisplay();
    const host = getHost();
    if (!prefs || !display || !host) return null;
    const effectiveCodec = hevcAutoFallback && prefs.codec === 'auto' ? 'H264' : prefs.codec;
    const preferHdr = shouldPreferHdr(prefs.dataSaver, display, host.codecs,
      effectiveCodec, viewerHdr?.matches, main10);
    return { effectiveCodec, preferHdr };
  }

  function hdrChanged() {
    if (!current) return false;
    const next = videoPreferences();
    return next !== null && current.preferHdr !== next.preferHdr;
  }

  function onHdrChange() {
    if (ov()?.hostUpdating || suppressAutoReconnect || !hdrChanged()) return;
    if (document.visibilityState !== 'visible') {
      pendingReconnect = true;
      return;
    }
    connect();
  }
  if (viewerHdr?.addEventListener) viewerHdr.addEventListener('change', onHdrChange);
  else viewerHdr?.addListener?.(onHdrChange);

  async function connect(switchDirection = false, {studioStartIntent=null}={}) {
    cancelPendingStudioIntent();pendingStudioIntent=studioStartIntent;
    suppressAutoReconnect = false;
    clearAutoReconnect(false);
    const generation = ++version;
    const hadPicture = Boolean(video.srcObject && video.videoWidth > 0 && $('connection').hidden);
    clearTimeout(connectOverlayTimer);
    retire(current);
    current = null;
    lastRtcStats = null;
    resetRemoteCursor();
    if (!hadPicture) video.srcObject = null;
    $('sound').disabled = true;
    const host = getHost();
    const display = getDisplay();
    const prefs = getPrefs();
    if (!host || !display || !prefs) {cancelPendingStudioIntent();return;}
    if (typeof window.RTCPeerConnection !== 'function') {
      cancelPendingStudioIntent();
      suppressAutoReconnect = true;
      clearAutoReconnect(true);
      ov()?.showConnection(t('conn.noWebRTC'), true, {
        context: 'WebRTC support',
        error: 'RTCPeerConnection unavailable',
      });
      return;
    }
    claimTab(display.id);
    if (hadPicture) {
      connectOverlayTimer = setTimeout(() => {
        if (generation === version) ov()?.showConnection(t('conn.connectingTo', { name: host.name }));
      }, 1500);
    } else if (ov()?.completedUpdateVersion) {
      ov().showConnection(t('update.reconnectingTitle', { version: ov().completedUpdateVersion }));
      $('connectionSub').textContent = t('update.reconnectingSub');
      $('connectionSub').hidden = false;
    } else {
      ov()?.showConnection(t('conn.connectingTo', { name: host.name }));
    }
    try {
      const preferences = videoPreferences();
      if (!preferences) return;
      const { effectiveCodec, preferHdr } = preferences;
      const pc = new RTCPeerConnection({ iceServers: [] });
      const channel = pc.createDataChannel('input');
      channel.binaryType = 'arraybuffer';
      let inputFailed = false;
      const mouseChannel = pc.createDataChannel('mouse', { ordered: false, maxRetransmits: 0 });
      const session = {
        pc,
        isInputHealthy: () => !inputFailed && channel.readyState === 'open',
        sendInput: inputSender(channel, mouseChannel),
        sendRaw: (text) => {
          if (channel.readyState !== 'open') return false;
          channel.send(text);
          return true;
        },
        audio: prefs.audio,
        preferHdr,
        id: null,
        offerMaxSize: null,
      };
      current = session;
      const recoverInput = () => {
        if (current !== session) return;
        inputFailed = true;
        snapshotRtcStats(pc);
        scheduleAutoReconnect(t('conn.lost'));
      };
      channel.onclose = channel.onerror = recoverInput;
      session.stopInputRecovery = () => { channel.onclose = channel.onerror = null; };
      ov()?.startSlowConnectDiag(session);
      const onDisplayConfigChanged = onDisplayChange(session);
      const directionSwitched = (reason = t('conn.directionSwitched')) => {
        if (current !== session) return;
        suppressAutoReconnect = true;
        stopSession({ deleteRemote: false });
        ov()?.showConnection(reason, true);
      };
      channel.onmessage = async ({ data }) => {
        if (session !== current) return;
        if (data instanceof ArrayBuffer || ArrayBuffer.isView(data)) {
          const msg = decodeHostMessage(data);
          if (!msg || current !== session) return;
          if (msg.type === 'host-update-state') {
            ov()?.receiveHostUpdate(msg.update);
            return;
          }
          if (msg.type === 'sas-result') {
            if (msg.ok === false) getTransfer?.()?.showToast(t('sas.requiresUnlock'), 5000);
            return;
          }
          if (msg.type === 'cursor-embedded') {
            stage.classList.toggle('cursor-embedded', !!msg.embedded);
            return;
          }
          if (msg.type === 'cursor-shape' && typeof msg.cursor === 'string') {
            const valid = ALLOWED_CURSOR_SHAPES.has(msg.cursor);
            const nextCursor = valid ? msg.cursor : 'default';
            stage.style.cursor = valid ? msg.cursor : '';
            setTouchCursorShape(nextCursor);
            return;
          }
          await getTransfer().handleRemoteMessage(msg);
          return;
        }
        if (data === 'studio-mic-failed') {
          session.studioMic?.fallback();
          return;
        }
        if (data === 'studio-pcm-failed' || data === 'studio-pcm-host-disabled') {
          session.studio?.fallback(data === 'studio-pcm-host-disabled'?'host-opt-in-off':'host-capture-failed');
          return;
        }
        if (data === 'display-configuration-changed') {
          await onDisplayConfigChanged();
          return;
        }
        if (data === 'session-locked') { stopSession(); ov()?.showLocked(); return; }
        if (data === 'direction-switched' || data === 'session-replaced') directionSwitched(data === 'session-replaced' ? t('conn.lost') : t('conn.directionSwitched'));
      };
      const stream = new MediaStream();
      let autoplayBlocked = false;
      const wantsAudio=()=>current===session&&!session.retiring&&getPrefs()?.audio===true;
      const syncAudioPolicy=()=>applyAudioLanePolicy({
        video,tracks:stream.getAudioTracks(),audioWanted:wantsAudio(),
        pcmActive:session.studio?.active===true,autoplayBlocked,
      });
      // Retire always disables old tracks, but an obsolete session must not
      // mutate the shared current video element during asynchronous cleanup.
      session.syncAudioPolicy=()=>{
        if(current===session) syncAudioPolicy();
        else for(const track of stream.getAudioTracks())track.enabled=false;
      };
      session.audioPolicySnapshot=()=>({wanted:wantsAudio(),videoMuted:video.muted,
        opusEnabled:stream.getAudioTracks().some(t=>t.enabled)});
      session.setAudioIntent=(enabled)=>{
        if(current!==session)return;
        if(!enabled){
          lastStudioInterruption=null;session.studioInterruption=null;
          syncAudioPolicy();void session.studio?.stop();
        } else {
          autoplayBlocked=false;syncAudioPolicy();
        }
      };
      session.studioPCMStatus = inspectStudioPCM({
        host, audio:prefs.audio, search:location.search, audioProfile:prefs.audioProfile, secureContext:globalThis.isSecureContext,
        suppressed:studioRetirements.blocked,
      });
      const requestedStudio=session.studioPCMStatus.requested;
      if(!prefs.audio||!samePCMFormat(lastStudioInterruption?.profile,requestedStudio))lastStudioInterruption=null;
      session.studioInterruption=lastStudioInterruption;
      const studioProfile = session.studioPCMStatus.stage==='preparing' ? requestedStudio : null;
      if (studioProfile) {
        const prepared = await prepareStudioPCM({pc, profile:studioProfile, api,
          bufferMode:prefs.studioBufferMode,concealment:prefs.studioConcealment,isAudioWanted:wantsAudio,startIntent:studioStartIntent,
          isCaptureAuthorized:()=>!studioRetirements.blocked,verifyHostReady:host.studioPCMReadyStatus===true,
          onDiagnostic:status=>{
            session.studioPCMStatus=status;
            if(current!==session||session.retiring)return;
            if(status.stage==='fallback'&&status.interrupted===true){
              lastStudioInterruption={profile:status.requested,reason:status.reason};
              session.studioInterruption=lastStudioInterruption;
            }else if(status.stage==='stopped'&&status.reason==='stopped-by-viewer'){
              lastStudioInterruption=null;session.studioInterruption=null;
            }
          },
          onActive:active=>{
            if (current !== session || session.retiring) return;
            if(active){lastStudioInterruption=null;session.studioInterruption=null;}
            syncAudioPolicy();
            refreshSound();
            if(video.srcObject===stream&&wantsAudio()&&!session.studio?.active)
              session.resumeVideo?.();
          },
          onFallback:({stopFailed})=>{
            if (current !== session) return;
            if (stopFailed) {
              // Cannot confirm capture stop: retire this session and reconnect
              // without Studio rather than leaving the optional source running.
              if(session.id)studioRetirements.track(session.id,false);
              connect();
            }
          },
        });
        if (generation !== version) { prepared?.retire(); return; }
        session.studio = prepared;
        // A viewer-only choice may have changed while the Worklet was loading.
        prepared?.setConcealment(getPrefs()?.studioConcealment==='comfort'?'comfort':'strict');
      }else studioStartIntent?.cancel();
      const maybeStartAuthorizedPCM=()=>{
        // Only this generation, exact acknowledged profile, connected peer,
        // and the unconsumed pre-resumed user permit can start capture.
        if(current!==session||generation!==version||session.retiring||!session.id||
           pc.connectionState!=='connected'||!wantsAudio()||!session.studio?.hasPendingStart)return;
        void session.studio.startAuthorized(session.id);
      };
      const micProfile = studioMicSuppressed || effectiveAudioProfile({search:location.search,audioProfile:prefs.audioProfile})!=='opus' ? null : chooseStudioMic({
        host,search:location.search,secureContext:globalThis.isSecureContext,
      });
      if (micProfile) {
        session.studioMic = prepareStudioMic({pc,api,
          onState:state=>{
            if(current!==session)return;
            const mic=$('studioMic');
            mic.setAttribute('aria-pressed',String(state==='active'));
            mic.textContent=state==='active'?'Mic on':state==='requesting'?'Cancel mic':'Mic stopped';
            mic.disabled=state==='stopped';
            $('studioMicInput').disabled=state!=='idle';
          },
          onFallback:({stopFailed})=>{
            if(current!==session)return;
            if(stopFailed){studioMicSuppressed=true;connect();}
          },
        });
      }
      let firstFrameReady = false;
      const isStreamReady = () => video.srcObject === stream && video.videoWidth > 0 && video.readyState >= 2;
      const markFirstFrameReady = () => {
        if (firstFrameReady) return;
        firstFrameReady = true;
        clearFirstFrameWatchdog(session, true);
        const acknowledge = () => session.sendRaw('video-ready');
        if (channel.readyState === 'open') acknowledge();
        else channel.addEventListener('open', acknowledge, { once: true });
      };
      session.onFirstFrame = () => {
        if (video.srcObject === stream && video.videoWidth > 0) markFirstFrameReady();
      };
      const scheduleFirstFrameWatchdog = () => {
        if (firstFrameReady || session.firstFrameTimer || current !== session ||
            document.visibilityState !== 'visible' || ov()?.hostUpdating || suppressAutoReconnect) return;
        session.firstFrameTimer = setTimeout(async () => {
          session.firstFrameTimer = null;
          if (current !== session || firstFrameReady || document.visibilityState !== 'visible' || ov()?.hostUpdating || suppressAutoReconnect) return;
          if (isStreamReady()) {
            markFirstFrameReady();
            ensureVideoPlaying();
            return;
          }
          const diagBefore = await readSessionVideoDiag(pc);
          if (current !== session || firstFrameReady || document.visibilityState !== 'visible' || ov()?.hostUpdating || suppressAutoReconnect) return;
          const keyframeRequested = (!diagBefore || !diagBefore.framesDecoded) &&
            Boolean(session.sendRaw('request-keyframe'));
          if (!keyframeRequested && (!diagBefore || !diagBefore.framesDecoded) && channel.readyState !== 'open') {
            channel.addEventListener('open', () => {
              if (current === session && !firstFrameReady) session.sendRaw('request-keyframe');
            }, { once: true });
          }
          ensureVideoPlaying();
          const retryWaitMs = 2500 + startupRecoveryAttempts * 2000;
          session.firstFrameTimer = setTimeout(async () => {
            session.firstFrameTimer = null;
            if (current !== session || firstFrameReady || document.visibilityState !== 'visible' || ov()?.hostUpdating || suppressAutoReconnect) return;
            if (isStreamReady()) {
              markFirstFrameReady();
              ensureVideoPlaying();
              return;
            }
            const diagAfter = await readSessionVideoDiag(pc);
            if (current !== session || firstFrameReady || document.visibilityState !== 'visible' || ov()?.hostUpdating || suppressAutoReconnect) return;
            const hostCodecs = Array.isArray(getHost()?.codecs) ? getHost().codecs : [];
            const hostSupportsH264 = hostCodecs.length === 0 || hostCodecs.includes('H264');
            if (hevcTracker.record({
              diagBefore,
              diagAfter,
              keyframeRequested,
              codecPref: getPrefs()?.codec,
              hostSupportsH264,
              alreadyFellBack: hevcAutoFallback,
              streamReady: isStreamReady(),
            })) {
              hevcAutoFallback = true;
              hevcTracker.reset();
              startupRecoveryAttempts = 0;
              clearAutoReconnect(false);
              const transfer = getTransfer?.();
              if (transfer && !transfer.hasActionToast?.()) {
                transfer.showToast(t('net.switchedH264'), 6000);
              }
              connect();
              return;
            }
            if (!diagAfter || !diagAfter.framesDecoded || !isStreamReady()) {
              if (startupRecoveryAttempts < 2) {
                startupRecoveryAttempts++;
                clearAutoReconnect(false);
                connect();
              } else {
                stopSession();
                ov()?.showConnection(t('conn.lost'), true, {
                  context: 'WebRTC video stream',
                  error: 'No video frames decoded after recovery retries',
                });
                const prefsNow = getPrefs();
                if (prefsNow) {
                  const actions = resolveSlowConnectActions({
                    ice: 'connected',
                    pkts: diagAfter?.packetsReceived || 0,
                    decoded: diagAfter?.framesDecoded ?? 0,
                    codecMime: diagAfter?.codec || '',
                    codecPref: prefsNow.codec,
                    dataSaver: prefsNow.dataSaver,
                    canH264: hostSupportsH264,
                  });
                  $('dataSaverButton').hidden = !actions.showDataSaver;
                  $('fallbackH264Button').hidden = !actions.showFallbackH264;
                  if (actions.showFallbackH264 || actions.showDataSaver) $('reconnect').hidden = true;
                }
              }
            } else {
              ensureVideoPlaying();
            }
          }, retryWaitMs);
        }, 1500);
      };
      session.armFirstFrameWatchdog = scheduleFirstFrameWatchdog;
      video.onloadeddata = () => {
        if (current !== session || video.srcObject !== stream || !video.videoWidth) return;
        clearTimeout(connectOverlayTimer);
        video.onloadeddata = null;
        markFirstFrameReady();
      };
      const ensureVideoPlaying = () => {
        if (current !== session || session.retiring || video.srcObject !== stream) return;
        syncAudioPolicy();
        refreshSound();
        video.play().catch(() => {
          if (current === session && wantsAudio() && !session.studio?.active && !video.muted) {
            autoplayBlocked = true;
            syncAudioPolicy();
            refreshSound();
            video.play().catch(() => {});
          }
        });
      };
      session.resumeVideo = ensureVideoPlaying;
      session.applyAudio = () => {
        if(!wantsAudio())void session.studio?.stop();
        autoplayBlocked = false;
        ensureVideoPlaying();
        refreshSound();
      };
      session.tryAutoUnmute = () => {
        if (!autoplayBlocked || !wantsAudio() || session.studio?.active || !video.muted || !video.srcObject) return;
        autoplayBlocked = false;
        syncAudioPolicy();
        refreshSound();
        video.play().catch(() => {
          if (current === session && wantsAudio() && !session.studio?.active) {
            autoplayBlocked = true;
            syncAudioPolicy();
            refreshSound();
          }
        });
      };
      const jb = createJitterBufferController(pc, () => current === session);
      session.stopJb = jb.stop;
      const presentationWatchdog = createPresentationWatchdog({
        video,
        isSessionActive: () => current === session && session.pc?.connectionState === 'connected',
        isSuppressed: () => Boolean(ov()?.hostUpdating || suppressAutoReconnect),
        readDiag: () => readSessionVideoDiag(pc),
        onResumeVideo: () => session.resumeVideo?.(),
        onRequestKeyframe: () => session.sendRaw('request-keyframe'),
        onReconnect: () => {
          clearAutoReconnect(true);
          connect();
        },
      });
      session.stopPresentationWatchdog = presentationWatchdog.stop;
      session.resetPresentationWatchdog = presentationWatchdog.reset;
      session.onPresentationPause = presentationWatchdog.onPause;
      session.onPresentationPlaying = presentationWatchdog.onPlaying;
      pc.ontrack = ({ track, receiver }) => {
        if (current !== session) return;
        stream.addTrack(track);
        if (track.kind === 'audio') track.enabled = wantsAudio()&&!session.studio?.active;
        if (track.kind === 'video') {
          jb.setReceiver(receiver);
          video.srcObject = stream;
          ensureVideoPlaying();
          track.onunmute = () => {
            if (current === session && video.paused) ensureVideoPlaying();
          };
        }
      };
      pc.oniceconnectionstatechange = () => {
        if (current !== session) return;
        lastIceState = pc.iceConnectionState || 'none';
        if (lastIceState === 'failed' || lastIceState === 'disconnected') snapshotRtcStats(pc);
      };
      pc.onconnectionstatechange = () => {
        if (current !== session) return;
        lastConnState = pc.connectionState || 'none';
        lastIceState = pc.iceConnectionState || lastIceState;
        if (pc.connectionState === 'disconnected' || pc.connectionState === 'failed') {
          ov()?.resetHud();
          void session.studio?.connectionLost();
          if(session.studioMic?.active||session.studioMic?.starting)session.studioMic.stop();
        }
        if (pc.connectionState === 'connected') {
          clearAutoReconnect(true);
          maybeStartAuthorizedPCM();
          if (!video.srcObject && stream.getVideoTracks().length > 0) video.srcObject = stream;
          ensureVideoPlaying();
          scheduleFirstFrameWatchdog();
          scheduleHide();
          jb.start();
          presentationWatchdog.start();
        } else if (pc.connectionState === 'disconnected') {
          jb.stop();
          presentationWatchdog.stop();
          snapshotRtcStats(pc);
          if (ov()?.hostUpdating) return;
          clearTimeout(disconnectTimer);
          disconnectTimer = setTimeout(() => {
            if (ov()?.hostUpdating || current !== session || pc.connectionState !== 'disconnected') return;
            scheduleAutoReconnect(t('conn.lost'));
          }, 1500);
        } else if (pc.connectionState === 'failed') {
          jb.stop();
          presentationWatchdog.stop();
          snapshotRtcStats(pc);
          if (ov()?.hostUpdating) return;
          if (!scheduleAutoReconnect(t('conn.lost'))) {
            video.pause();
            video.srcObject = null;
            ov()?.showConnection(t('conn.lost'), true, {
              context: 'WebRTC session',
              error: `PeerConnection failed (ice=${pc.iceConnectionState || 'unknown'})`,
            });
          }
        }
      };
      const transceiver = pc.addTransceiver('video', { direction: 'recvonly' });
      const streamGeometry = {
        pixelWidth: Math.max(2, Math.floor(Math.round(display.pixelWidth) / 2) * 2),
        pixelHeight: Math.max(2, Math.floor(Math.round(display.pixelHeight) / 2) * 2),
      };
      const requestFps = prefs.fps;
      const offerFps = getOfferFps();
      let autoHEVC = !preferHdr && effectiveCodec === 'auto' &&
        await supportsEfficientHEVC(host.codecs, localCodecs, streamGeometry, requestFps);
      const preferred = codecName(preferHdr ? 'H265' : (effectiveCodec === 'auto' ? (autoHEVC ? 'H265' : 'H264') : effectiveCodec));
      if (localCodecs.length && transceiver.setCodecPreferences) {
        transceiver.setCodecPreferences(sortVideoCodecs(localCodecs, preferred, autoHEVC, preferHdr));
      }
      if (prefs.audio) pc.addTransceiver('audio', { direction: 'recvonly' });
      const offerMeta = await setViewerOffer(pc, streamGeometry, offerFps, effectiveCodec, preferHdr, requestFps);
      // The browser connects to the private UDP candidate in the host answer.
      if (generation !== version) return;
      session.preferHdr = Boolean(offerMeta.hdr);
      if (preferHdr && !session.preferHdr) {
        main10 = false;
        autoHEVC = effectiveCodec === 'auto' &&
          await supportsEfficientHEVC(host.codecs, localCodecs, streamGeometry, requestFps);
        if (generation !== version) return;
      }
      const request = {
        sdp: pc.localDescription.sdp,
        displayID: display.id,
        fps: requestFps,
        audio: prefs.audio,
        showCursor: false,
        clientId: getClientId(),
      };
      if (session.studio) request.studioPCM = session.studio.offer;
      if (session.studioMic) request.studioMic = session.studioMic.offer;
      if (prefs.dataSaver) request.maxBitrateMbps = 3;
      if (prefs.codec !== 'auto') request.codec = prefs.codec;
      if (offerMeta.hdr && !prefs.dataSaver) {
        request.hdr = true;
        if (prefs.codec === 'auto') request.preferredCodec = 'H265';
      } else if (autoHEVC) request.preferredCodec = 'H265';
      else if (hevcAutoFallback && prefs.codec === 'auto') request.preferredCodec = 'H264';
      if (offerMeta?.hevcLevel) request.hevcLevel = offerMeta.hevcLevel;
      if (switchDirection) request.switchDirection = true;
      const maxSize = resolveOfferMaxSize(touchViewer, streamGeometry, Boolean(prefs.dataSaver));
      if (maxSize) {
        request.maxWidth = maxSize.maxWidth;
        request.maxHeight = maxSize.maxHeight;
      }
      session.offerMaxSize = maxSize ? { maxWidth: maxSize.maxWidth, maxHeight: maxSize.maxHeight } : null;
      session.fps = request.fps;
      const answer = await api('/api/offer', 'POST', request);
      session.id = answer.sessionID;
      if (generation !== version) {
        retire(session);
        return;
      }
      session.studio?.confirm(answer);
      if (session.studioMic?.confirm(answer)) {
        const mic=$('studioMic'), select=$('studioMicInput');
        mic.hidden=select.hidden=false;mic.disabled=false;mic.textContent='Mic';
        mic.setAttribute('aria-pressed','false'); select.disabled=false;
        select.replaceChildren(new Option('Browser default input',''));
        session.studioMic.devices().then(devices=>{
          if(current!==session||session.studioMic.closed)return;
          for(const d of devices)if(d.id)select.add(new Option(d.label||'Audio input '+select.length,d.id));
        });
        mic.onclick=()=>{
          if(current!==session)return;
          if(session.studioMic.active||session.studioMic.starting)void session.studioMic.stop();
          else void session.studioMic.start(session.id,select.value);
        };
      }
      await pc.setRemoteDescription({ type: 'answer', sdp: answer.sdp });
      if (generation !== version) return;
      maybeStartAuthorizedPCM();
      onSessionReady?.();
      $('sound').disabled = false;
      ensureVideoPlaying();
    } catch (error) {
      if (generation !== version) return;
      retire(current);
      current = null;
      resetRemoteCursor();
      if (error.status === 401 || error.authRequired) {
        suppressAutoReconnect = true;
        clearAutoReconnect(true);
        ov()?.showAuth();
      } else if (error.code === 'session-locked') {
        suppressAutoReconnect = true;
        clearAutoReconnect(true);
        ov()?.showLocked();
      } else if (error.code === 'reverse-control') {
        suppressAutoReconnect = true;
        clearAutoReconnect(true);
        ov()?.showConnection(t('conn.reverseControl', { name: host.name }), true);
        $('reconnect').hidden = $('addVirtualButton').hidden = true;
        $('switchDirection').hidden = $('keepDirection').hidden = false;
      } else if (error.status && error.status >= 400 && error.status < 500) {
        suppressAutoReconnect = true;
        clearAutoReconnect(true);
        ov()?.showConnection(t('conn.failed'), true, {
          context: 'WebRTC signaling',
          error: error.detail || error.message || `HTTP ${error.status}`,
        });
      } else if (!scheduleAutoReconnect(error.detail || error.message)) {
        ov()?.showConnection(t('conn.failed'), true, {
          context: 'WebRTC signaling',
          error: error.detail || error.message || String(error),
        });
      }
    } finally {
      // Unclaimed tickets close their silent context. Claimed contexts
      // belong exclusively to their prepared session's retirement path.
      studioStartIntent?.cancel();
      if(pendingStudioIntent===studioStartIntent)pendingStudioIntent=null;
    }
  }

  const unlockAutoplayAudio = () => {
    current?.tryAutoUnmute?.();
    if (current?.pc?.connectionState === 'connected' && video.paused && video.srcObject) {
      clearTimeout(pauseResumeTimer);
      pauseResumeAttempts = 0;
      current.resumeVideo?.();
    }
  };
  stage.addEventListener('pointerdown', unlockAutoplayAudio, { capture: true, passive: true });
  window.addEventListener('keydown', unlockAutoplayAudio, { capture: true, passive: true });
  video.addEventListener('pause', () => {
    const session = current;
    session?.onPresentationPause?.();
    clearTimeout(pauseResumeTimer);
    if (!session || session.pc?.connectionState !== 'connected' || document.visibilityState !== 'visible' || !video.srcObject || ov()?.hostUpdating || suppressAutoReconnect || pauseResumeAttempts >= 2) return;
    pauseResumeTimer = setTimeout(() => {
      if (current !== session || session.pc?.connectionState !== 'connected' || document.visibilityState !== 'visible' || !video.paused || !video.srcObject || ov()?.hostUpdating || suppressAutoReconnect) return;
      pauseResumeAttempts++;
      session.resumeVideo?.();
    }, 250);
  });

  video.onplaying = () => {
    clearTimeout(pauseResumeTimer);
    if (pauseResumeAttempts > 0) {
      pauseResumeTimer = setTimeout(() => {
        if (!video.paused) pauseResumeAttempts = 0;
      }, 2000);
    }
    if (ov()?.hostUpdating) return;
    current?.onFirstFrame?.();
    current?.onPresentationPlaying?.();
    if (current?.isInputHealthy()) clearAutoReconnect(true);
    const updatedVersion = ov()?.completedUpdateVersion ?? null;
    if (updatedVersion !== null) {
      getTransfer().showToast(t('update.completedToast', { version: updatedVersion }), 5000);
      ov()?.clearCompletedUpdateVersion();
    }
    clearTimeout(connectOverlayTimer);
    ov()?.clearSlowConnect();
    $('connection').hidden = true;
    refreshSound();
    if (!panel.open) stage.focus({ preventScroll: true });
    onFirstFrame();
  };

  const recoverConnection = (event) => {
    if (event?.type === 'visibilitychange') current?.resetPresentationWatchdog?.();
    if (document.visibilityState !== 'visible' || ov()?.hostUpdating || suppressAutoReconnect || !getDisplay()) return;
    const state = current?.pc?.connectionState;
    if (pendingReconnect || !current || state === 'disconnected' || state === 'failed' || state === 'closed') {
      clearAutoReconnect(true);
      connect();
      return;
    }
    if (state === 'connected') {
      current.armFirstFrameWatchdog?.();
    }
    if (state === 'connected' && video.srcObject) {
      const session = current;
      clearTimeout(pauseResumeTimer);
      pauseResumeAttempts = 0;
      const playVideo = () => session.resumeVideo?.();
      if (event?.type === 'visibilitychange') {
        session.sendRaw('request-keyframe');
        if (touchViewer) {
          const activeStream = video.srcObject;
          video.srcObject = null;
          requestAnimationFrame(() => {
            if (current !== session || document.visibilityState !== 'visible') return;
            if (!video.srcObject) video.srcObject = activeStream;
            playVideo();
          });
        } else if (video.paused) {
          playVideo();
        }
        clearTimeout(foregroundWatchdog);
        readSessionVideoDiag(session.pc).then((before) => {
          if (before?.framesDecoded == null || current !== session) return;
          foregroundWatchdog = setTimeout(async () => {
            if (current !== session || document.visibilityState !== 'visible' || ov()?.hostUpdating || suppressAutoReconnect) return;
            const after = await readSessionVideoDiag(session.pc);
            if (current !== session || document.visibilityState !== 'visible') return;
            if (after?.framesDecoded != null && after.framesDecoded <= before.framesDecoded) {
              clearAutoReconnect(true);
              connect();
            }
          }, 1200);
        });
      } else if (video.paused) {
        playVideo();
      }
    }
  };
  document.addEventListener('visibilitychange', recoverConnection);
  window.addEventListener('online', recoverConnection);

  return {
    get current() { return current; },
    get generation() {return version;},
    get studioRetirementPending(){return studioRetirements.blocked;},
    getConnStates: () => ({ ice: lastIceState, conn: lastConnState }),
    getRtcStats: () => lastRtcStats,
    snapshotRtcStats,
    recordRtcStats,
    readInboundVideoDiag: readSessionVideoDiag,
    clearConnectOverlay,
    setSuppressAutoReconnect,
    resetStartupRecovery,
    resetHevcAutoFallback,
    claimTab,
    hdrChanged,
    onHdrChange,
    stopSession,
    confirmStudioRetryRetired,
    connect,
    retireOnPageHide,
  };
}
