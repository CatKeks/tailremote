// SPDX-License-Identifier: AGPL-3.0-or-later
// Loopback-only authenticated carrier for actual AOO callback packets. Synthetic
// blocks and synthetic video bytes only; no physical capture or device access.
package main

import (
 "bufio"
 "context"
 "crypto/sha256"
 "encoding/binary"
 "errors"
 "fmt"
 "io"
 "net"
 "os"
 "os/exec"
 "strconv"
 "sync"
 "time"

 "github.com/quic-go/quic-go"
)

const (
 aooForward byte=1
 aooReverse byte=2
 videoKind byte=3
 mediaHeader=24
 mediaMax=1000
 maxBridgeIn=128
 maxBridgeOut=32
 audioDeadline=55*time.Millisecond
 videoDeadline=45*time.Millisecond
 arrivalDeadline=150*time.Millisecond
)
type bridgeStats struct {
 Matched, Silence, NonMarker, Duplicates, Starts, Underrun, Overrun, DropEvents, ResendEvents, Unexpected, Overflow uint32
}
type bridge struct{ cmd *exec.Cmd; in io.WriteCloser; out *bufio.Reader; closed bool }
func startBridge(ctx context.Context,path string,p profile,count,buffer int)(*bridge,error){
 // Caller chooses the locally built project executable; never resolves a
 // network path or arbitrary peer input. Context bounds worker lifetime.
 cmd:=exec.CommandContext(ctx,path,strconv.Itoa(p.Rate),strconv.Itoa(p.Bits),strconv.Itoa(count),strconv.Itoa(buffer))
 cmd.Stderr=os.Stderr
 in,e:=cmd.StdinPipe();if e!=nil{return nil,e}
 out,e:=cmd.StdoutPipe();if e!=nil{in.Close();return nil,e}
 if e=cmd.Start();e!=nil{in.Close();return nil,e}
 return &bridge{cmd:cmd,in:in,out:bufio.NewReader(out)},nil
}
func append32(dst []byte,n uint32)[]byte{return binary.LittleEndian.AppendUint32(dst,n)}
func appendBatch(dst []byte,packets [][]byte)([]byte,error){
 if len(packets)>maxBridgeIn{return nil,errors.New("bridge input bound")}
 dst=append32(dst,uint32(len(packets)))
 for _,p:=range packets{
  if len(p)==0||len(p)>mediaMax{return nil,errors.New("bridge media bound")}
  dst=append32(dst,uint32(len(p)));dst=append(dst,p...)
 }
 return dst,nil
}
func read32(r io.Reader)(uint32,error){var b [4]byte;_,e:=io.ReadFull(r,b[:]);return binary.LittleEndian.Uint32(b[:]),e}
func readBatch(r io.Reader)([][]byte,error){
 n,e:=read32(r);if e!=nil{return nil,e}
 if n>maxBridgeOut{return nil,errors.New("bridge response bound")}
 out:=make([][]byte,n)
 for i:=range out{
  n,e:=read32(r);if e!=nil{return nil,e}
  if n==0||n>mediaMax{return nil,errors.New("bridge response packet bound")}
  out[i]=make([]byte,n);if _,e=io.ReadFull(r,out[i]);e!=nil{return nil,e}
 }
 return out,nil
}
func (b *bridge)step(tick uint32,f,r [][]byte)([][]byte,[][]byte,bridgeStats,error){
 var s bridgeStats
 req,e:=appendBatch(append32(nil,tick),f);if e!=nil{return nil,nil,s,e}
 req,e=appendBatch(req,r);if e!=nil{return nil,nil,s,e}
 if e=putAll(b.in,req);e!=nil{return nil,nil,s,e}
 fo,e:=readBatch(b.out);if e!=nil{return nil,nil,s,e}
 ro,e:=readBatch(b.out);if e!=nil{return nil,nil,s,e}
 fields:=[]*uint32{&s.Matched,&s.Silence,&s.NonMarker,&s.Duplicates,&s.Starts,&s.Underrun,&s.Overrun,&s.DropEvents,&s.ResendEvents,&s.Unexpected,&s.Overflow}
 for _,v:=range fields{*v,e=read32(b.out);if e!=nil{return nil,nil,s,e}}
 return fo,ro,s,nil
}
func(b *bridge)finish()error{
 if b.closed{return nil};b.closed=true
 e:=putAll(b.in,append32(nil,^uint32(0)));b.in.Close()
 w:=b.cmd.Wait();if e!=nil{return e};return w
}
func(b *bridge)abort(){if !b.closed{b.closed=true;b.in.Close();b.cmd.Process.Kill();b.cmd.Wait()}}

type mediaPacket struct { kind byte; seq uint32; stamp uint64; data []byte }
func mediaEncode(kind byte,epoch,seq uint32,stamp uint64,body []byte)[]byte{
 d:=make([]byte,mediaHeader+len(body));copy(d,"TRAD");d[4]=1;d[5]=kind
 binary.LittleEndian.PutUint32(d[8:12],epoch);binary.LittleEndian.PutUint32(d[12:16],seq)
 binary.LittleEndian.PutUint64(d[16:24],stamp);copy(d[mediaHeader:],body);return d
}
func mediaParse(d []byte,epoch uint32,maxSeq uint32)(mediaPacket,error){
 var m mediaPacket
 if len(d)<=mediaHeader||len(d)>mediaHeader+mediaMax||string(d[:4])!="TRAD"||d[4]!=1||d[5]<1||d[5]>3||d[6]!=0||d[7]!=0||binary.LittleEndian.Uint32(d[8:12])!=epoch{
  return m,errors.New("invalid AOO envelope")
 }
 m=mediaPacket{d[5],binary.LittleEndian.Uint32(d[12:16]),binary.LittleEndian.Uint64(d[16:24]),d}
 if m.seq>=maxSeq||m.stamp>uint64((maxSeconds+1)*1_000_000){return mediaPacket{},errors.New("AOO envelope range")}
 return m,nil
}
// In this test, a bounded per-session oracle lets us prove byte-exact delivery
// AND avoid passing structurally untrusted AOO data to the C++ worker. It is
// NOT a production MAC; cryptography is done by mutually authenticated QUIC.
// A real external peer requires hardened AOO parsing and stream-ID authorization.
type oracle struct{ mu sync.Mutex; values [4][][32]byte; set [4][]bool; count [4]int; max uint32 }
func newOracle(max uint32)*oracle{
 o:=&oracle{max:max}
 for i:=1;i<4;i++{o.values[i]=make([][32]byte,max);o.set[i]=make([]bool,max)}
 return o
}
func(o *oracle) add(p mediaPacket)bool{
 if p.kind<1||p.kind>3||p.seq>=o.max{return false}
 o.mu.Lock();defer o.mu.Unlock()
 if o.set[p.kind][p.seq]{return false}
 o.values[p.kind][p.seq]=sha256.Sum256(p.data);o.set[p.kind][p.seq]=true;o.count[p.kind]++;return true
}
func(o *oracle) verify(p mediaPacket)bool{
 o.mu.Lock();defer o.mu.Unlock()
 return p.kind>=1&&p.kind<=3&&p.seq<o.max&&o.set[p.kind][p.seq]&&o.values[p.kind][p.seq]==sha256.Sum256(p.data)
}
type queueCounts struct { Enqueued, QueueDropped, Evicted, Expired, Submitted, APIErrors, SubmittedPastDeadline [4]int; MaxDepth int; MaxSendCallMS float64 }
type mediaQueue struct {
 mu sync.Mutex
 fifo,audio,video []mediaPacket
 priority bool
 done bool
 stats queueCounts
}
func newQueue(priority bool)*mediaQueue{return &mediaQueue{priority:priority}}
func(q *mediaQueue)push(v mediaPacket){
 q.mu.Lock();defer q.mu.Unlock()
 k:=v.kind
 if q.done{q.stats.QueueDropped[k]++;return}
 if !q.priority{
  if len(q.fifo)>=40{q.stats.QueueDropped[k]++;return}
  q.fifo=append(q.fifo,v)
 }else if k==videoKind{
  if len(q.video)>=16{
   // Old video becomes obsolete; never displace audio to keep it.
   q.video=q.video[1:];q.stats.Evicted[k]++
  }
  q.video=append(q.video,v)
 }else{
  if len(q.audio)>=8{
   old:=q.audio[0];q.audio=q.audio[1:];q.stats.Evicted[old.kind]++
  }
  q.audio=append(q.audio,v)
 }
 q.stats.Enqueued[k]++
 depth:=len(q.fifo)+len(q.audio)+len(q.video)
 if depth>q.stats.MaxDepth{q.stats.MaxDepth=depth}
}
func deadline(k byte)time.Duration{if k==videoKind{return videoDeadline};return audioDeadline}
func mediaAge(origin time.Time,p mediaPacket)time.Duration{return time.Since(origin)-time.Duration(p.stamp)*time.Microsecond}
func(q *mediaQueue)pop(origin time.Time,videoOK bool)(mediaPacket,bool,bool){
 q.mu.Lock();defer q.mu.Unlock()
 purge:=func(a []mediaPacket)[]mediaPacket{
  for len(a)>0&&mediaAge(origin,a[0])>deadline(a[0].kind){q.stats.Expired[a[0].kind]++;a=a[1:]}
  return a
 }
 q.fifo=purge(q.fifo);q.audio=purge(q.audio);q.video=purge(q.video)
 var a *[]mediaPacket
 if !q.priority&&len(q.fifo)>0{a=&q.fifo}else if len(q.audio)>0{a=&q.audio}else if videoOK&&len(q.video)>0{a=&q.video}
 if a==nil{return mediaPacket{},false,q.done&&len(q.fifo)+len(q.audio)+len(q.video)==0}
 v:=(*a)[0];*a=(*a)[1:];return v,true,false
}
func(q *mediaQueue)close(){q.mu.Lock();q.done=true;q.mu.Unlock()}
func(q *mediaQueue)report()queueCounts{q.mu.Lock();defer q.mu.Unlock();return q.stats}
func(q *mediaQueue)account(v mediaPacket,e error,elapsed time.Duration,expired bool){
 q.mu.Lock();defer q.mu.Unlock()
 if e!=nil{q.stats.APIErrors[v.kind]++}else{q.stats.Submitted[v.kind]++;if expired{q.stats.SubmittedPastDeadline[v.kind]++}}
 if ms:=float64(elapsed)/float64(time.Millisecond);ms>q.stats.MaxSendCallMS{q.stats.MaxSendCallMS=ms}
}
// Capacity heuristic (not BBR or a congestion controller): spare fraction of
// the carrier's measured cwnd/RTT after reserving the audio+control demand.
// If video budget is zero, video waits briefly then expires; QUIC still
// enforces its own congestion controller. The library has an uncancellable
// internal DATAGRAM queue, so receiver deadlines remain mandatory.
func videoBudget(cwnd uint64,rtt time.Duration,p profile)float64{
 if rtt<time.Millisecond{rtt=time.Millisecond}
 audioBytes:=float64(p.Rate*p.Bits*2/8)+float64(p.Rate)/framesPerPacket*80
 b:=float64(cwnd)/rtt.Seconds()*0.72-audioBytes*1.20-16000
 if b<0{return 0};if b>375000{return 375000};return b
}
func scheduleMedia(ctx context.Context,origin time.Time,p profile,q *mediaQueue,c *quic.Conn){
 nextVideo:=origin
 for ctx.Err()==nil{
  budget:=float64(375000)
  if q.priority{st:=c.ConnectionStats();budget=videoBudget(st.CongestionWindow,st.SmoothedRTT,p)}
  v,ok,done:=q.pop(origin,budget>0&&!time.Now().Before(nextVideo))
  if done{return}
  if !ok{if !waitUntil(ctx,time.Now().Add(time.Millisecond)){return};continue}
  before:=time.Now();err:=c.SendDatagram(v.data)
  q.account(v,err,time.Since(before),mediaAge(origin,v)>deadline(v.kind))
  if q.priority&&v.kind==videoKind&&budget>0{nextVideo=time.Now().Add(time.Duration(float64(len(v.data))/budget*float64(time.Second)))}
 }
}
type mediaRXStats struct { Exact, OnTime, TooLate, Reordered, Invalid, Replay, IPCQueueDrop [4]int; Age [4]latencyStats }
func receiveMedia(ctx context.Context,origin time.Time,c *quic.Conn,epoch uint32,o *oracle,allowed byte,out chan<- []byte)mediaRXStats{
 var s mediaRXStats
 var windows [4]replayWindow
 var ages [4][]time.Duration
 for{
  d,e:=c.ReceiveDatagram(ctx);if e!=nil{break}
  p,e:=mediaParse(d,epoch,o.max)
  if e!=nil{ s.Invalid[0]++;continue }
  k:=p.kind
  if (k!=allowed&&!(allowed==aooForward&&k==videoKind))||!o.verify(p){s.Invalid[k]++;continue}
  ok,oo:=windows[k].accept(p.seq);if !ok{s.Replay[k]++;continue}
  if oo{s.Reordered[k]++}
  s.Exact[k]++
  age:=mediaAge(origin,p);if age<0{age=0}
  ages[k]=append(ages[k],age)
  if age>arrivalDeadline{s.TooLate[k]++;continue}
  s.OnTime[k]++
  if k!=videoKind{
   // Dedicated bounded receive queue. Under overload discard rather than
   // alternate between late audio and unbounded backlog.
   select{case out<-append([]byte(nil),d[mediaHeader:]...):default:s.IPCQueueDrop[k]++}
  }
 }
 for k:=1;k<4;k++{s.Age[k]=latencies(ages[k])}
 return s
}
func drainBridge(q chan []byte)[][]byte{
 out:=make([][]byte,0,len(q))
 for len(out)<maxBridgeIn{select{case p:=<-q:out=append(out,p);default:return out}}
 return out
}
type secureCase struct { Name string; PCM profile; Path pathProfile; Priority bool; Video bool; BufferMS int }
var secureCases=[]secureCase{
 {"aoo-local",profile{44100,16},pathProfile{0,0,true,0},true,false,60},
 {"aoo-video-fifo-reordered",profile{44100,16},pathProfile{25,70,false,0},false,true,120},
 {"aoo-video-priority-reordered",profile{44100,16},pathProfile{25,70,false,0},true,true,120},
 {"aoo-video-fifo-loss",profile{44100,16},pathProfile{25,70,false,5},false,true,120},
 {"aoo-video-priority-loss",profile{44100,16},pathProfile{25,70,false,5},true,true,120},
 {"aoo-video-priority-48-24-loss",profile{48000,24},pathProfile{25,70,false,5},true,true,120},
}
type secureResult struct {
 Case string; Profile string; Seconds,BufferMS int; Priority,Video bool; Path pathProfile
 Generated [4]int; ForwardQueue,ReverseQueue queueCounts; ForwardRX,ReverseRX mediaRXStats
 Bridge bridgeStats; Control probeStats; Proxy proxyStats
 QUICRTTMS float64; QUICCongestionWindow, QUICPacketsLost uint64
 MaxWorkerStepMS, MaxTickLateMS float64
}
func runSecureCase(ca secureCase,seconds int,worker string)(secureResult,error){
 r:=secureResult{Case:ca.Name,Profile:ca.PCM.label(),Seconds:seconds,BufferMS:ca.BufferMS,Priority:ca.Priority,Video:ca.Video,Path:ca.Path}
 if seconds<1||seconds>8||!ca.PCM.valid(){return r,errors.New("secure duration/profile bound")}
 ctx,cancel:=context.WithTimeout(context.Background(),time.Duration(seconds+16)*time.Second);defer cancel()
 st,ct,err:=newTLS();if err!=nil{return r,err}
 ss,err:=loopSocket();if err!=nil{return r,err};defer ss.Close()
 cs,err:=loopSocket();if err!=nil{return r,err};defer cs.Close()
 px,err:=newProxy(ctx,cs.LocalAddr().(*net.UDPAddr),ss.LocalAddr().(*net.UDPAddr),ca.Path)
 if err!=nil{return r,err};defer px.Close()
 listener,err:=quic.Listen(ss,st,config());if err!=nil{return r,err};defer listener.Close()
 accepted:=make(chan connResult,1);go func(){v,e:=listener.Accept(ctx);accepted<-connResult{v,e}}()
 client,err:=quic.Dial(ctx,cs,px.front.LocalAddr(),ct,config());if err!=nil{return r,err}
 defer client.CloseWithError(0,"secure lab end")
 sr:=<-accepted;if sr.err!=nil{return r,sr.err};server:=sr.c
 defer server.CloseWithError(0,"secure lab end")
 unblockDone:=make(chan struct{});defer close(unblockDone)
 go func(){select{case <-ctx.Done():client.CloseWithError(0,"lab deadline");server.CloseWithError(0,"lab deadline");case <-unblockDone:}}()
 count:=uint32(ca.PCM.Rate*seconds/framesPerPacket)
 ctrl,err:=negotiate(ctx,client,server,ca.PCM,count);if err!=nil{return r,err}
 // Strict profile negotiation followed by an explicit separate Start.
 pre,stopPre:=context.WithTimeout(ctx,150*time.Millisecond)
 _,preErr:=client.ReceiveDatagram(pre);stopPre()
 if !errors.Is(preErr,context.DeadlineExceeded){return r,fmt.Errorf("unexpected pre-Start result: %v",preErr)}
 if err=ctrl.start();err!=nil{return r,err}
 b,err:=startBridge(ctx,worker,ca.PCM,int(count),ca.BufferMS);if err!=nil{return r,err};defer b.abort()
 px.lossActive.Store(true)
 origin:=time.Now()
 qf,qb:=newQueue(ca.Priority),newQueue(true)
 // Each kind's sequence count bounded by 8-second media/test limit.
 o:=newOracle(16384)
 fIn,bIn:=make(chan []byte,maxBridgeIn),make(chan []byte,maxBridgeIn)
 rxCtx,stopRx:=context.WithCancel(ctx);defer stopRx()
 frx,brx:=make(chan mediaRXStats,1),make(chan mediaRXStats,1)
 go func(){frx<-receiveMedia(rxCtx,origin,client,ctrl.epoch,o,aooForward,fIn)}()
 go func(){brx<-receiveMedia(rxCtx,origin,server,ctrl.epoch,o,aooReverse,bIn)}()
 fDone,bDone:=make(chan struct{}),make(chan struct{})
 go func(){scheduleMedia(ctx,origin,ca.PCM,qf,server);close(fDone)}()
 go func(){scheduleMedia(ctx,origin,ca.PCM,qb,client);close(bDone)}()
 controls:=make(chan probeStats,1)
 go func(){controls<-probes(ctx,origin,time.Duration(seconds)*time.Second,ctrl)}()
 var seq [4]uint32
 enqueue:=func(kind byte,stamp uint64,data []byte,q *mediaQueue)error{
  raw:=mediaEncode(kind,ctrl.epoch,seq[kind],stamp,data)
  v:=mediaPacket{kind,seq[kind],stamp,raw};seq[kind]++
  if !o.add(v){return errors.New("oracle capacity/duplicate")}
  q.push(v);return nil
 }
 video:=make([]byte,1000);var videoFrame int
 drainTicks:=uint32(ca.PCM.Rate*850/1000/framesPerPacket)
 for tick:=uint32(0);tick<count+drainTicks;tick++{
  stamp:=uint64(tick)*framesPerPacket*1_000_000/uint64(ca.PCM.Rate)
  at:=origin.Add(time.Duration(stamp)*time.Microsecond)
  if !waitUntil(ctx,at){return r,ctx.Err()}
  if ms:=float64(time.Since(at))/float64(time.Millisecond);ms>r.MaxTickLateMS{r.MaxTickLateMS=ms}
  before:=time.Now()
  outF,outB,s,e:=b.step(tick,drainBridge(fIn),drainBridge(bIn))
  if e!=nil{return r,e}
  r.Bridge=s
  if ms:=float64(time.Since(before))/float64(time.Millisecond);ms>r.MaxWorkerStepMS{r.MaxWorkerStepMS=ms}
  for _,d:=range outF{if e=enqueue(aooForward,stamp,d,qf);e!=nil{return r,e}}
  for _,d:=range outB{if e=enqueue(aooReverse,stamp,d,qb);e!=nil{return r,e}}
  // Synthetic 30-fps video bursts ~3 Mbps payload, generated not encoded.
  // Alternating 12/13 x 1000 B packets represents 12,500 bytes per frame.
  if ca.Video{
   for videoFrame<seconds*30 && uint64(videoFrame)*1_000_000/30<=stamp{
    videoStamp:=uint64(videoFrame)*1_000_000/30
    for i:=0;i<12+videoFrame%2;i++{
     for j:=range video{video[j]=byte(uint32(j)^seq[videoKind])}
     if e=enqueue(videoKind,videoStamp,video,qf);e!=nil{return r,e}
    }
    videoFrame++
   }
  }
 }
 if err=b.finish();err!=nil{return r,err}
 qf.close();qb.close();<-fDone;<-bDone
 waitUntil(ctx,time.Now().Add(180*time.Millisecond))
 stopRx();r.ForwardRX=<-frx;r.ReverseRX=<-brx;r.Control=<-controls
 r.ForwardQueue=qf.report();r.ReverseQueue=qb.report()
 o.mu.Lock();r.Generated=o.count;o.mu.Unlock()
 r.Proxy=px.stats();s:=server.ConnectionStats()
 r.QUICRTTMS=float64(s.SmoothedRTT)/float64(time.Millisecond)
 r.QUICCongestionWindow=s.CongestionWindow;r.QUICPacketsLost=s.PacketsLost
 if ctx.Err()!=nil{return r,ctx.Err()}
 if r.ForwardRX.Invalid!=[4]int{}||r.ReverseRX.Invalid!=[4]int{}||r.ForwardRX.Replay!=[4]int{}||r.ReverseRX.Replay!=[4]int{}||
  r.Control.Received!=r.Control.Planned||r.Control.Invalid!=0||r.Control.Error!=""||r.Proxy.Unexpected!=0||r.Proxy.Oversize!=0||
  r.Bridge.Unexpected!=0||r.Bridge.Overflow!=0{
  return r,errors.New("secure AOO integrity/control invariant failed")
 }
 if !ca.Video&&(r.Bridge.Starts<1||r.Bridge.Duplicates!=0||r.Bridge.NonMarker!=0||r.Bridge.Matched<uint32(int(count)*95/100)||r.ForwardRX.Exact[aooForward]!=r.Generated[aooForward]){
  return r,errors.New("local exact wire / synthetic playout baseline failed")
 }
 return r,nil
}
