import { api } from './api.js';
import { copyTextToClipboard } from './clipboard-data.js';
import { t } from './i18n.js';
import { canSwapCtrlCmd } from './input.js';
import { VIEWER_AUDIO_PROFILES, viewerAudioProfile as effectiveAudioProfile, parseAudioProfile, audioProfileLabel, studioActualAudio, studioReasonText } from './studio-pcm-session.js';

export function formatNetworkPath(path) {
  if (!path) return '';
  if (path === 'direct') return 'Direct';
  if (path === 'peer-relay') return 'Peer relay';
  if (path.startsWith('relay:')) {
    const region = path.slice(6).trim();
    return region ? 'DERP (' + region + ')' : 'DERP';
  }
  return '';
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
  const audioTitle=value=>value==='opus'?'Standard Opus':audioProfileLabel(parseAudioProfile(value)).replace(' · long packets','');
  for(const value of VIEWER_AUDIO_PROFILES) {
    const option=el('option',audioTitle(value));
    option.value=value; audioSelect.append(option);
  }
  audioSelect.value=effectiveAudioProfile({search:location.search,audioProfile:prefs.audioProfile});
  audioRow.append(audioLabel,audioSelect);
  content.append(audioRow);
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
    if(!profilePending)audioSelect.value=value;
    audioSelect.disabled=profilePending||actionPending;
    audioSelect.setAttribute('aria-busy',String(profilePending||actionPending));
    const host=getHost();
    const d=session?.studio?.diagnostics?.() || session?.studioPCMStatus;
    const policy=session?.audioPolicySnapshot?.();
    const stage=d?.stage;
    const profile=parseAudioProfile(value),longPacket=profile?.version===3;
    const enabled=host?.studioPCMVersion===2;
    const supported=host?.platform==='windows';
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
    const hint=value==='opus'?
      (host?.platform==='windows'?'Standard compressed stereo.':'Standard compressed stereo.'):
      !supported?'This PCM profile is not supported on this host. Opus stays available.':
      !enabled?'On the remote PC, enable “Allow Studio PCM audio” in the local TailRemote panel, then press Retry PCM once.':
      !longSupported?'PCM requires a compatible Windows host. Opus stays available.':
      !p.audio?'Turn Sound on, then explicitly press Start PCM.':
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

  relayFixBtn.onclick = async () => {
    const path = formatNetworkPath(lastNetworkPath) || 'DERP';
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
    network.textContent = join(formatNetworkPath(lastNetworkPath), lastRttText, lastMbpsText) || 'Waiting for network…';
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
      lastNetworkPath = record.networkPath || '';
      renderNetwork();
      previousSender = record;
    } catch (error) {
      if (isVisible(session)) sender.textContent = error?.message || String(error);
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
  };
  const onStatsTick = (session, report, error) => {
    if (!session?.id || !isVisible(session)) return;
    resetSessionStats(session);
    if (error) receiver.textContent = error?.message || String(error);
    else if (report) applyReceiverReport(session, report);
    void readSender(session);
  };
  details.ontoggle = () => {
    stopStats?.();
    stopStats = null;
    if (!details.open) return;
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
  const audioTimer=setInterval(()=>{
    if(panel.open&&audioSelect.isConnected)renderStudioControl(getCurrent());
  },400);
  return {
    syncDataSaverUi,
    dispose() {
      disposed=true;clearInterval(audioTimer);
      stopStats?.();
      stopStats = null;
      clearTimeout(relayCopyTimer);
      relayCopyTimer = null;
    },
  };
}
