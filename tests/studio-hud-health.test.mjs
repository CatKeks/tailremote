import test from 'node:test';
import assert from 'node:assert/strict';
import {observedNetworkPath,resolveHudHealth,classifyWeakEvidence,resolveWeakNetworkHint,createWeakNetworkDetector} from '../web/overlay.js';

test('route claims use actual observed host path only',()=>{
  assert.equal(observedNetworkPath('direct'),'direct');
  assert.equal(observedNetworkPath('relay:hel'),'relay');
  assert.equal(observedNetworkPath('relay:'),'relay');
  assert.equal(observedNetworkPath('peer-relay'),'relay');
  for(const path of [null,undefined,'','unknown','DERP','turn','direct?relay','relay',42])
    assert.equal(observedNetworkPath(path),'unknown');
  assert.equal(resolveWeakNetworkHint({path:'direct',dataSaver:true}),'net.slowHintDirect');
  assert.equal(resolveWeakNetworkHint({path:'',dataSaver:true}),'net.slowHintUnknown');
  for(const path of ['relay:hel','relay:','peer-relay'])
    assert.equal(resolveWeakNetworkHint({path,dataSaver:true}),'net.slowHintCheckRelay');
  assert.equal(resolveWeakNetworkHint({path:'direct',dataSaver:false}),'net.slowHint');
  for(const path of ['direct','relay:hel','peer-relay',''])
    assert.equal(resolveWeakNetworkHint({path,reason:'render',dataSaver:true}),'net.renderDropsHint');
});

test('idle low FPS and 108 ms do not turn a direct desktop red',()=>{
  assert.deepEqual(resolveHudHealth({rttMs:108,lossPct:0,pktsDelta:4,framesDroppedDelta:0,fps:4}),
    {networkState:'ok',hudState:'ok',renderTrouble:false});
  assert.equal(resolveHudHealth({rttMs:120}).networkState,'warn');
  assert.equal(resolveHudHealth({rttMs:260}).networkState,'err');
  assert.equal(resolveHudHealth({rttMs:null,pktsDelta:4,fps:2}).hudState,'unknown');
  assert.equal(resolveHudHealth({rttMs:108,lossPct:50,pktsDelta:2}).hudState,'ok');
  assert.equal(resolveHudHealth({rttMs:108,lossPct:1,pktsDelta:100}).hudState,'warn');
  assert.equal(resolveHudHealth({rttMs:108,lossPct:4,pktsDelta:100}).hudState,'err');
});

test('measured dropped video frames separate from network RTT and loss',()=>{
  assert.deepEqual(resolveHudHealth({rttMs:108,lossPct:0,pktsDelta:100,framesDroppedDelta:6}),
    {networkState:'ok',hudState:'warn',renderTrouble:true});
  assert.equal(classifyWeakEvidence({rttMs:108,pktsDelta:100,framesDroppedDelta:6}),'render');
  assert.equal(classifyWeakEvidence({rttMs:240,pktsDelta:100,framesDroppedDelta:6}),'network');
  assert.equal(classifyWeakEvidence({rttMs:108,lossPct:5,pktsDelta:100,framesDroppedDelta:6}),'network');
  assert.equal(classifyWeakEvidence({rttMs:108,lossPct:50,pktsDelta:2,framesDroppedDelta:6}),null);
  assert.equal(classifyWeakEvidence({rttMs:108,lossPct:0,pktsDelta:100,fps:2}),null);
});

test('sustained same-type evidence only, warmup and one-shot gate retained',()=>{
  const net={rttMs:230,pktsDelta:50},render={rttMs:108,pktsDelta:50,framesDroppedDelta:5},idle={rttMs:108,pktsDelta:2};
  const guard=createWeakNetworkDetector({warmupTicks:2,requiredStreak:3});
  for(let i=0;i<2;i++)assert.equal(guard.sample(net).trigger,false);
  assert.equal(guard.sample(net).streak,1);
  assert.equal(guard.sample(render).streak,1);
  assert.equal(guard.sample(render).streak,2);
  assert.equal(guard.sample(idle).streak,0);
  assert.equal(guard.sample(net).streak,1);
  assert.equal(guard.sample(net).trigger,false);
  assert.equal(guard.sample({...net,canTrigger:false}).trigger,false);
  assert.equal(guard.sample(net).trigger,true);
  assert.equal(guard.sample(net).trigger,false);
  guard.reset();
  assert.equal(guard.sample(idle).streak,0);
});
