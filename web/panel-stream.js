import { api } from './api.js';
import { copyTextToClipboard } from './clipboard-data.js';
import { t } from './i18n.js';
import { canSwapCtrlCmd } from './input.js';
import { AUDIO_PROFILES, effectiveAudioProfile, STUDIO_BUFFER_MODES, normalizeStudioBufferMode, normalizeStudioConcealment, studioBufferConfig, parseAudioProfile, audioProfileLabel, studioActualAudio, studioReasonText } from './studio-pcm-session.js';

export function formatNetworkPath(path) {
  if (typeof path !== 'string'||!path) return '';
  if (path === 'direct') return 'Direct';
  if (path === 'peer-relay') return 'Peer relay';
  if (path.startsWith('relay:')) {
    const region = path.slice(6).trim();
    return region ? 'DERP (' + region + ')' : 'DERP';
  }
  return '';
}

// Newer Windows hosts expose bounded capture telemetry. Treat an absent
// field as unsupported (not zero), never echo endpoint identities, raw
// audio or an arbitrary host-supplied diagnostic string.
export function formatStudioSourceDiagnostics(source) {
  if(!source||typeof source!=='object')return '';
  const count=(label,value)=>Number.isSafeInteger(value)&&value>=0?`${label} ${value}`:'';
  const failureText={
    'capture-init-failed':'capture initialization failed',
    'capture-endpoint-changed':'capture endpoint changed',
    'capture-endpoint-unavailable':'capture endpoint unavailable',
    'capture-device-error':'capture device error',
    'capture-discontinuity':'capture discontinuity',
    'idle-clock-stalled':'idle sample clock stalled',
    'capture-source-mismatch':'capture source mismatch',
    'capture-invalid-samples':'capture invalid samples',
  };
  const failure=typeof source.sourceFailure==='string'&&Object.hasOwn(failureText,source.sourceFailure)?
    `source failure: ${failureText[source.sourceFailure]}`:'';
  return [
    typeof source.sourceIdle==='boolean'?(source.sourceIdle?
      source.sourceFrames===0&&Number.isSafeInteger(source.idleGeneratedFrames)&&source.idleGeneratedFrames>0?
        'Idle render: generated digital silence (no native buffers)':'source last idle':'source last active'):'',
    count('source frames',source.sourceFrames),
    count('silent source frames',source.sourceSilentFrames),
    count('idle-generated frames',source.idleGeneratedFrames),
    count('source buffers',source.sourceBuffers),
    count('source discontinuities',source.sourceDiscontinuities),
    failure,
  ].filter(Boolean).join(' · ');
}

export function el(tag, text, css) {
  const n = document.createElement(tag);
  if (text) n.textContent = text;
  if (css) n.className = css;
  return n;
}

export function segmentedField(parent, label, choices, selected, onChange) {
  const row = el('div', null, 'field');
  const group = el('div', null, 'segmented');
  group.setAttribute('role', 'group');
  group.setAttribute('aria-label', label);
  const buttons = [];
  for (const [value, title] of choices) {
    const button = el('button', title);
    button.type = 'button';
    button.setAttribute('aria-pressed', String(value === selected));
    button.onclick = () => {
      for (const item of buttons) item.setAttribute('aria-pressed', String(item === button));
      onChange(value);
    };
    buttons.push(button);
    group.append(button);
  }
  row.append(el('span', label), group);
  parent.append(row);
  return row;
}

export function renderStreamPanel({
  panel,
  content,
  touchViewer,
  input,
  getHost,
  getPrefs,
  getSwapCtrlCmd,
  setSwapCtrlCmd,
  getCurrent,
  save,
  setDataSaver,
  selectAudioProfile,
  startStudioPCM,
  selectStudioBuffer,
  selectStudioConcealment,
  refreshHud,
  subscribeRtcStats,
  getLatestRtcStats,
  closePanel,
}) {
  const prefs = getPrefs();
  const modeRow = segmentedField(
    content,
    t('panel.streamMode'),
    [
      ['auto', t('panel.auto')],
      ['saver', t('panel.dataSaver')],
    ],
    prefs.dataSaver ? 'saver' : 'auto',
    (value) => setDataSaver(value === 'saver'),
  );
  const modeButtons = [...modeRow.querySelectorAll('.segmented button')];
  const syncDataSaverUi = (isSaver) => {
    if (modeButtons[0]) modeButtons[0].setAttribute('aria-pressed', String(!isSaver));
    if (modeButtons[1]) modeButtons[1].setAttribute('aria-pressed', String(Boolean(isSaver)));
  };
  content.append(el('p', t('panel.streamModeDesc'), 'sub'));
  const audioRow=el('div',null,'field');
  const audioLabel=el('label','Audio mode');
  audioLabel.htmlFor='studioAudioProfile';
  const audioSelect=el('select');
  audioSelect.id='studioAudioProfile';
  const audioTitle=value=>value==='opus'?'Standard Opus':audioProfileLabel(parseAudioProfile(value));
  for(const value of AUDIO_PROFILES) {
    const option=el('option',audioTitle(value));
    option.value=value; audioSelect.append(option);
  }
  audioSelect.value=effectiveAudioProfile({search:location.search,audioProfile:prefs.audioProfile});
  audioRow.append(audioLabel,audioSelect);
  content.append(audioRow);
  const bufferRow=el('div',null,'field');
  const bufferLabel=el('label','PCM buffer');
  bufferLabel.htmlFor='studioBufferMode';
  const bufferSelect=el('select');
  bufferSelect.id='studioBufferMode';
  for(const [key,label] of [['low','Low · 20–22 ms'],['balanced','Balanced · 60–65 ms'],['robust','Robust · 100–109 ms']]){
    const option=el('option',label);
    option.value=key;bufferSelect.append(option);
  }
  bufferSelect.value=normalizeStudioBufferMode(prefs.studioBufferMode);
  bufferRow.append(bufferLabel,bufferSelect);
  content.append(bufferRow);
  const bufferStatus=el('p',null,'sub');
  bufferStatus.id='studioBufferStatus';
  content.append(bufferStatus);
  const concealRow=el('div',null,'field');
  const concealLabel=el('label','PCM gaps');concealLabel.htmlFor='studioConcealment';
  const concealSelect=el('select');concealSelect.id='studioConcealment';
  for(const [key,title] of [['strict','Strict (missing frames silent)'],['comfort','Smooth edges (synthetic only)']]){
    const option=el('option',title);option.value=key;concealSelect.append(option);
  }
  concealSelect.value=normalizeStudioConcealment(prefs.studioConcealment);
  concealRow.append(concealLabel,concealSelect);content.append(concealRow);
  const concealHelp=el('p',null,'sub');content.append(concealHelp);
  concealSelect.onchange=()=>{
    if(!selectStudioConcealment(concealSelect.value))choiceError=true;
    renderStudioControl(getCurrent());
  };
  const audioStatus=el('p',null,'sub');
  audioStatus.id='studioAudioStatus';
  audioStatus.setAttribute('role','status');
  content.append(audioStatus);
  const audioHelp=el('p',null,'sub');
  content.append(audioHelp);
  const studioStartRow=el('div',null,'modeActions');
  studioStartRow.hidden=true;
  const studioStart=el('button','Start PCM','panelActionBtn');
  studioStart.id='studioAudioAction';
  studioStart.type='button';
  studioStartRow.append(studioStart);
  content.append(studioStartRow);
  let profilePending=false, actionPending=false, choiceError=false, disposed=false;
  async function changeAudioProfile(value,retry=false) {
    if(profilePending||actionPending)return;
    profilePending=true;choiceError=false;renderStudioControl(getCurrent());
    try {
      if(!await selectAudioProfile(value,retry))choiceError=true;
    } catch { choiceError=true; }
    finally {
      profilePending=false;
      if(!disposed)renderStudioControl(getCurrent());
    }
  }
  audioSelect.onchange=()=>void changeAudioProfile(audioSelect.value);
  bufferSelect.onchange=async()=>{
    if(profilePending||actionPending)return;
    const mode=bufferSelect.value;
    if(!Object.hasOwn(STUDIO_BUFFER_MODES,mode))return;
    profilePending=true;choiceError=false;renderStudioControl(getCurrent());
    try { if(!await selectStudioBuffer(mode))choiceError=true; }
    catch { choiceError=true; }
    finally {profilePending=false;if(!disposed)renderStudioControl(getCurrent());}
  };
  studioStart.onclick=async event=>{
    const session=getCurrent(),stage=session?.studio?.diagnostics?.().stage;
    if(!getPrefs()?.audio||profilePending||actionPending||!session)return;
    actionPending=true;choiceError=false;renderStudioControl(session);
    try{
      if(['waiting-connection','starting','awaiting-packets','active'].includes(stage))
        await session.studio?.stop();
      else {
        // startStudioPCM reserves any needed browser activation synchronously
        // in this click, even when a fresh offer is required. Quality choice,
        // render ticks and generic reconnects do not authorize PCM.
        if(!await startStudioPCM(audioSelect.value,event))choiceError=true;
      }
    }catch{choiceError=true;}
    finally{actionPending=false;if(!disposed)renderStudioControl(getCurrent());}
  };
  function renderStudioControl(session) {
    const p=getPrefs();
    if(!p||disposed)return;
    const value=effectiveAudioProfile({search:location.search,audioProfile:p.audioProfile});
    const mode=normalizeStudioBufferMode(p.studioBufferMode);
    const conceal=normalizeStudioConcealment(p.studioConcealment);
    if(!profilePending){audioSelect.value=value;bufferSelect.value=mode;concealSelect.value=conceal;}
    audioSelect.disabled=bufferSelect.disabled=concealSelect.disabled=profilePending||actionPending;
    audioSelect.setAttribute('aria-busy',String(profilePending||actionPending));
    bufferSelect.setAttribute('aria-busy',String(profilePending||actionPending));
    const host=getHost();
    const d=session?.studio?.diagnostics?.() || session?.studioPCMStatus;
    const actualConceal=d?.concealmentMode;
    const concealText=value==='opus'?'Only PCM uses this setting.':
      (conceal==='comfort'?'Smooths missing-media edges with short synthetic ramps; received PCM remains exact, missing frames still counted.':'Missing frames play as silence; no synthetic audio.')+
      (actualConceal&&actualConceal!==conceal?(session?.studio?.active?' Applying…':' Saved for next PCM start.'):'');
    if(concealHelp.textContent!==concealText)concealHelp.textContent=concealText;
    const policy=session?.audioPolicySnapshot?.();
    const stage=d?.stage;
    const profile=parseAudioProfile(value),longPacket=profile?.version===3;
    const enabled=host?.studioPCMVersion===2;
    const supported=host?.platform==='windows' || (!longPacket&&host?.platform==='macos' && host?.studioPCMRates?.includes(profile?.rate));
    const longSupported=!longPacket||host?.studioPCMLongVersion===3;
    const selected=audioTitle(value);
    const interrupted=d?.interrupted===true||Boolean(session?.studioInterruption);
    const actual=studioActualAudio({wanted:p.audio===true,pcmActive:session?.studio?.active===true,
      opusEnabled:policy?.opusEnabled,videoMuted:policy?.videoMuted,ready:Boolean(session?.id),
      interrupted,pcmRequested:value!=='opus',stage});
    const reason=studioReasonText(d?.reason)||studioReasonText(session?.studioInterruption?.reason);
    const detail=profilePending?'Applying audio settings…':actionPending?'Audio action in progress…':
      value!=='opus'&&p.audio&&stage!=='active'&&reason?reason:
      choiceError?'Could not complete the audio action. Check the host/browser and retry.':'';
    const status=`Requested: ${selected} · Actual: ${actual}${detail?' · '+detail:''}`;
    if(audioStatus.textContent!==status)audioStatus.textContent=status;
    const q=d?.playout, cfg=studioBufferConfig(mode,profile);
    const rate=profile?.rate||48000,frames=profile?.frames||120;
    const ms=n=>Math.round(n*frames*1000/rate);
    const shownTarget=d?.bufferMode===mode&&Number.isInteger(q?.target)?q.target:cfg.target;
    const bufferText=value==='opus'?'PCM buffer only. No effect on Opus.':
      `Target ${ms(shownTarget)} ms · start ${ms(cfg.target)} ms, adaptive max ${ms(cfg.maxTarget)} ms; not end-to-end delay.${q?.targetIncreases?' Raised '+q.targetIncreases+'× after underrun.':''} Changing buffer reconnects; press Start PCM when ready.`;
    if(bufferStatus.textContent!==bufferText)bufferStatus.textContent=bufferText;
    const hint=value==='opus'?
      (host?.platform==='windows'?'Standard compressed stereo (128 kbps on this Windows host).':'Standard compressed stereo.'):
      !supported?'This PCM profile is not supported on this host. Opus stays available.':
      !enabled?'On the remote PC, enable “Allow Studio PCM audio” in the local TailRemote panel, then press Retry PCM once.':
      !longSupported?'Long PCM packets require the experimental Windows host update. Standard PCM and Opus stay available.':
      !p.audio?'Turn Sound on, then explicitly press Start PCM.':
      longPacket?`Experimental uncompressed stereo, ${frames} frames per packet (${(frames*1000/rate).toFixed(2)} ms). Lower packet overhead; missing packets contain more samples. Sustained missing media returns to Opus. Retry PCM is one click; no automatic restart.`:
      'Uncompressed stereo. Opus plays until PCM starts; Stop PCM returns to Opus. Retry PCM is one explicit click.';
    if(audioHelp.textContent!==hint)audioHelp.textContent=hint;
    const busy=['waiting-connection','starting','awaiting-packets','active'].includes(stage);
    const retry=interrupted||stage==='fallback'||stage==='blocked';
    studioStartRow.hidden=value==='opus';
    studioStart.textContent=actionPending?'Working…':busy?(stage==='waiting-connection'?'Cancel PCM':'Stop PCM'):retry?'Retry PCM':'Start PCM';
    studioStart.disabled=profilePending||actionPending||!p.audio||!session||
      (stage==='waiting-gesture'&&session.pc?.connectionState!=='connected');
  }
  segmentedField(
    content,
    t('panel.statsHud'),
    [
      ['off', t('panel.off')],
      ['on', t('panel.on')],
    ],
    prefs.hud ? 'on' : 'off',
    (v) => {
      const currentPrefs = getPrefs();
      if (!currentPrefs) return;
      currentPrefs.hud = v === 'on';
      save();
      refreshHud();
    },
  );
  if (getHost()?.platform === 'windows') {
    const cadBtn = el('button', t('panel.sendCad'), 'panelActionBtn');
    cadBtn.type = 'button';
    cadBtn.onclick = () => {
      input?.sendSas?.();
      closePanel();
    };
    content.append(cadBtn);
  }
  const details = el('details');
  const summary = el('summary', t('panel.advanced'));
  details.append(summary);
  if (canSwapCtrlCmd(getHost()?.platform, touchViewer)) {
    segmentedField(details, t('panel.swapCtrlCmd'), [['off', t('panel.off')], ['on', t('panel.on')]],
      getSwapCtrlCmd?.() ? 'on' : 'off', (v) => setSwapCtrlCmd?.(v === 'on'));
  }
  const readings = el('dl', null, 'readings');
  function reading(label) {
    const value = el('dd', 'Waiting for media…');
    readings.append(el('dt', label), value);
    return value;
  }
  const sender = reading('Host Encoder');
  const receiver = reading('Browser Decoder');
  const network = reading('Connection');
  const studioViewer = reading('Studio PCM');
  const studioPlayout = reading('Studio Playout');
  const studioHost = reading('Studio Host');
  const relayFixRow = el('dd', null, 'relay-fix-row');
  relayFixRow.hidden = true;
  const relayFixBtn = el('button', t('panel.relayFixAction'), 'relay-fix-btn');
  relayFixBtn.type = 'button';
  let relayCopyTimer = null;
  let stopStats = null;
  let previousSession, previousSender, previousReceiver, samplingSender;
  let lastNetworkPath = '';
  let lastRttText = '';
  let lastMbpsText = '';
  const profileText = p => [44100,48000].includes(p?.rate)&&[16,24].includes(p?.bits) ? `${p.rate/1000} kHz / ${p.bits}-bit${p.version===3&&[160,240].includes(p.frames)?' · v3 '+p.frames+' frames':' · v2 120 frames'}` : '';
  const count = v => Number.isSafeInteger(v)&&v>=0 ? v : 0;
  function renderStudioViewer(session) {
    const d=session?.studio?.diagnostics?.() || session?.studioPCMStatus;
    renderStudioControl(session);
    if(!d||d.stage==='opus'){
      studioViewer.textContent='Opus (not requested)';
      studioPlayout.textContent='No PCM playout';
      return;
    }
    const profile=profileText(d.requested);
    const selected=profileText(d.selected);
    const policy=session?.audioPolicySnapshot?.();
    const db=v=>Number.isInteger(v)&&v>=-120&&v<=0?`${v} dBFS`:'—';
    studioViewer.textContent=join(profile&&'Requested '+profile,selected&&'Selected '+selected,
      d.stage==='active'?'PCM active':d.stage==='fallback'?'Opus fallback':d.stage,
      d.reason, d.channelState && 'DC '+d.channelState,
      `RX ${count(d.receivedPackets)} packets / ${count(d.receivedBytes)} bytes / ${count(d.receivedSignalPackets)} signal packets, peak ${db(d.rxPeakDbfs)}`,
      d.contextState&&`context ${d.contextState}, PCM gain ${d.pcmGain}`,
      policy&&`Sound ${policy.wanted?'on':'off'}, Opus track ${policy.opusEnabled?'on':'off'}, video ${policy.videoMuted?'muted':'unmuted'}`);
    const q=d.playout;
    studioPlayout.textContent=q?join(
      `accepted ${count(q.accepted)}, dropped ${count(q.dropped)}, gaps ${count(q.gaps)}`,
      `late ${count(q.lateDrops)}, far ${count(q.farDrops)}, duplicate ${count(q.duplicateDrops)}, invalid ${count(q.invalidDrops)}`,
      `queue ${count(q.queued)}/target ${count(q.target)}, high ${count(q.highWater)}/capacity ${count(q.capacity)}, floor ${count(q.targetFloor)}/ceiling ${count(q.maxTarget)}, increases ${count(q.targetIncreases)}`,
      `arrival max gap ${d.selected?.rate?Math.round(count(q.maxArrivalGapFrames)*1000/d.selected.rate):0}ms, burst ${count(q.maxArrivalBurstPackets)} packets`,
      `reanchors ${count(q.reanchors)}, skipped ${count(q.skippedPackets)}, discarded ${count(q.discardedOnReanchor)}`,
      `played ${count(q.playedPacketFrames)} frames, buffering ${count(q.bufferedSilenceFrames)} (preroll ${count(q.preStartSilenceFrames)}, after start ${count(q.postStartSilenceFrames)}), underruns ${count(q.underruns)}`,
      `received signal frames ${count(q.nonzeroRenderedFrames)}, peak ${db(q.renderPeakDbfs)}, RMS ${db(q.renderRmsDbfs)}`,
      `gap mode ${d.concealmentMode==='comfort'?'smooth edges':'strict'}, synthetic ramp-eligible frames ${count(q.concealedGapFrames)} gap / ${count(q.concealedUnderrunFrames)} underrun`
    ):'Waiting for Worklet stats…';
  }
  function renderStudioHost(record) {
    const d=record?.studioPCM;
    const unavailable=record?.audioEndpointUnavailable===true?'Host audio output unavailable; ask the local owner to check the selected output.':'';
    studioHost.textContent=!d?join('No selected PCM profile',unavailable):join(profileText(d), d.state,unavailable,
      d.txReady?'channel ready':'channel not ready',d.captureRunning?'capture running':'capture stopped',
      d.revoked&&'revoked',formatStudioSourceDiagnostics(d),`queued ${count(d.queued)} / DTLS ${count(d.handed)}`,
      `drops: full ${count(d.fullDrops)}, stale ${count(d.staleDrops)}, transport ${count(d.transportDrops)}, revoked ${count(d.revokedDrops)}`,
      Number.isSafeInteger(d.cwndDrops)&&`transport: cwnd ${count(d.cwndDrops)}, flight ${count(d.flightDrops)}, peer ${count(d.peerDrops)}, control ${count(d.controlDrops)}, DTLS ${count(d.dtlsDrops)}, other ${count(d.otherDrops)}`);
  }

  relayFixBtn.onclick = async () => {
    if (!lastNetworkPath.startsWith('relay:')) return;
    const path = formatNetworkPath(lastNetworkPath);
    if (!path) return;
    const detail = lastRttText ? ' (' + lastRttText + ')' : '';
    const host = getHost().name || 'this host';
    const prompt = t('panel.relayFixPrompt', { path, detail, host });
    await copyTextToClipboard(prompt);
    relayFixBtn.textContent = t('panel.relayFixCopied');
    clearTimeout(relayCopyTimer);
    relayCopyTimer = setTimeout(() => {
      relayCopyTimer = null;
      relayFixBtn.textContent = t('panel.relayFixAction');
    }, 1800);
  };
  relayFixRow.append(relayFixBtn);
  readings.append(relayFixRow);
  details.append(readings);
  content.append(details);

  const join = (...values) => values.filter(Boolean).join(' · ');
  const renderNetwork = () => {
    network.textContent = join(formatNetworkPath(lastNetworkPath)||'Path unknown', lastRttText, lastMbpsText);
    relayFixRow.hidden = !lastNetworkPath.startsWith('relay:');
  };
  const isVisible = (session) =>
    document.visibilityState === 'visible' &&
    session === getCurrent() &&
    panel.open &&
    details.open &&
    details.isConnected;

  function mediaReadout(record, implementation, efficient, timeKey, frameKey, previous) {
    const count = record[frameKey] - (previous?.[frameKey] ?? 0);
    const seconds = record[timeKey] - (previous?.[timeKey] ?? 0);
    return join(
      record[implementation],
      record[efficient] === true && 'HW',
      record.frameWidth && record.frameHeight && record.frameWidth + ' × ' + record.frameHeight,
      Number.isFinite(record.framesPerSecond) && Math.round(record.framesPerSecond) + ' fps',
      count > 0 && seconds >= 0 && `${((seconds * 1000) / count).toFixed(1)} ms/f`,
    );
  }
  async function readSender(session) {
    if (samplingSender || !session?.id || session.pc.connectionState !== 'connected' || !isVisible(session)) return;
    samplingSender = true;
    try {
      const record = await api('/api/sessions/' + encodeURIComponent(session.id) + '/stats');
      if (!isVisible(session)) return;
      sender.textContent =
        mediaReadout(
          record,
          'encoderImplementation',
          'powerEfficientEncoder',
          'totalEncodeTime',
          'framesEncoded',
          previousSender,
        ) || 'Waiting for encoder…';
      lastNetworkPath = typeof record.networkPath === 'string'?record.networkPath:'';
      renderNetwork();
      previousSender = record;
      renderStudioHost(record);
      renderStudioViewer(session);
    } catch (error) {
      if (isVisible(session)) {
        sender.textContent = error?.message || String(error); studioHost.textContent='Host diagnostics unavailable';
        lastNetworkPath=''; renderNetwork();
      }
    } finally {
      samplingSender = false;
    }
  }
  function applyReceiverReport(session, report) {
    if (session !== getCurrent() || !panel.open || !details.isConnected || !report) return;
    const inbound = [...report.values()].find(
      (r) => r.type === 'inbound-rtp' && r.kind === 'video',
    );
    if (!inbound) return;
    const codec = report.get(inbound.codecId)?.mimeType?.split('/')[1];
    if (!details.open) return;
    const pair = report.get(report.get(inbound.transportId)?.selectedCandidatePairId);
    const dt = previousReceiver ? (inbound.timestamp - previousReceiver.timestamp) / 1000 : 0;
    const bits = (inbound.bytesReceived - previousReceiver?.bytesReceived) * 8;
    receiver.textContent = join(
      codec,
      mediaReadout(
        inbound,
        'decoderImplementation',
        'powerEfficientDecoder',
        'totalDecodeTime',
        'framesDecoded',
        previousReceiver,
      ),
      Number.isFinite(inbound.framesDropped) && `dropped ${inbound.framesDropped}`,
    );
    lastRttText = Number.isFinite(pair?.currentRoundTripTime)
      ? `${Math.round(pair.currentRoundTripTime * 1000)} ms RTT`
      : '';
    lastMbpsText = dt > 0 && bits >= 0 ? (bits / 1e6 / dt).toFixed(1) + ' Mbps' : '';
    renderNetwork();
    previousReceiver = inbound;
  }
  const resetSessionStats = (session) => {
    if (session === previousSession) return;
    previousSession = session;
    previousReceiver = previousSender = null;
    lastNetworkPath = lastRttText = lastMbpsText = '';
    renderNetwork();
    studioHost.textContent='Waiting for host…';
    renderStudioViewer(session);
  };
  const onStatsTick = (session, report, error) => {
    if (!session?.id || !isVisible(session)) return;
    resetSessionStats(session);
    renderStudioViewer(session);
    if (error) receiver.textContent = error?.message || String(error);
    else if (report) applyReceiverReport(session, report);
    void readSender(session);
  };
  details.ontoggle = () => {
    stopStats?.();
    stopStats = null;
    if (!details.open) return;
    lastNetworkPath=''; renderNetwork(); // a reopened panel needs a fresh path sample
    const session = getCurrent();
    if (session?.id && isVisible(session)) {
      resetSessionStats(session);
      const cached = getLatestRtcStats?.(session);
      if (cached) applyReceiverReport(session, cached);
      void readSender(session);
    }
    if (subscribeRtcStats) {
      stopStats = subscribeRtcStats(onStatsTick);
    }
  };
  const current = getCurrent();
  if (current) {
    const cached = getLatestRtcStats?.(current);
    if (cached) applyReceiverReport(current, cached);
    else current.pc.getStats().then((report) => applyReceiverReport(current, report)).catch((error) => {
      if (current === getCurrent() && panel.open && details.isConnected) receiver.textContent = error.message;
    });
  }

  renderStudioControl(getCurrent());
  const audioTimer=setInterval(()=> {
    if(panel.open&&audioSelect.isConnected)renderStudioControl(getCurrent());
  },400);
  return {
    syncDataSaverUi,
    dispose() {
      disposed=true;
      clearInterval(audioTimer);
      stopStats?.();
      stopStats = null;
      clearTimeout(relayCopyTimer);
      relayCopyTimer = null;
    },
  };
}
