import { api } from './api.js';
import { copyTextToClipboard } from './clipboard-data.js';
import { t } from './i18n.js';
import { canSwapCtrlCmd } from './input.js';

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
  const studioStartRow=el('dd',null,'relay-fix-row');
  studioStartRow.hidden=true;
  const studioStart=el('button','Start PCM','relay-fix-btn');
  studioStart.type='button';
  studioStartRow.append(studioStart);
  readings.append(studioStartRow);
  studioStart.onclick=()=>{
    const session=getCurrent();
    if(getPrefs()?.audio && session?.studio?.diagnostics?.().stage==='waiting-gesture') {
      studioStart.disabled=true;
      void session.studio.start(session.id);
    }
  };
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
  const profileText = p => [44100,48000].includes(p?.rate)&&[16,24].includes(p?.bits) ? `${p.rate/1000} kHz / ${p.bits}-bit` : '';
  const count = v => Number.isSafeInteger(v)&&v>=0 ? v : 0;
  function renderStudioViewer(session) {
    const d=session?.studio?.diagnostics?.() || session?.studioPCMStatus;
    studioStartRow.hidden=!(d?.stage==='waiting-gesture' && getPrefs()?.audio);
    studioStart.disabled=!session || session.pc?.connectionState!=='connected';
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
      `queue ${count(q.queued)}/target ${count(q.target)}, max ${count(q.highWater)}`,
      `reanchors ${count(q.reanchors)}, skipped ${count(q.skippedPackets)}, discarded ${count(q.discardedOnReanchor)}`,
      `played ${count(q.playedPacketFrames)} frames, buffering ${count(q.bufferedSilenceFrames)}, underruns ${count(q.underruns)}`,
      `signal frames ${count(q.nonzeroRenderedFrames)}, peak ${db(q.renderPeakDbfs)}, RMS ${db(q.renderRmsDbfs)}`
    ):'Waiting for Worklet stats…';
  }
  function renderStudioHost(record) {
    const d=record?.studioPCM;
    studioHost.textContent=!d?'No selected PCM profile':join(profileText(d), d.state,
      d.txReady?'channel ready':'channel not ready',d.captureRunning?'capture running':'capture stopped',
      d.revoked&&'revoked',`queued ${count(d.queued)} / DTLS ${count(d.handed)}`,
      `drops: full ${count(d.fullDrops)}, stale ${count(d.staleDrops)}, transport ${count(d.transportDrops)}, revoked ${count(d.revokedDrops)}`);
  }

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
      renderStudioHost(record);
      renderStudioViewer(session);
    } catch (error) {
      if (isVisible(session)) {sender.textContent = error?.message || String(error); studioHost.textContent='Host diagnostics unavailable';}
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

  return {
    syncDataSaverUi,
    dispose() {
      stopStats?.();
      stopStats = null;
      clearTimeout(relayCopyTimer);
      relayCopyTimer = null;
    },
  };
}
