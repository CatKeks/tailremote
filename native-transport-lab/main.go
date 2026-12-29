// SPDX-License-Identifier: AGPL-3.0-or-later
// Loopback-only synthetic native transport laboratory; not a remote access app.
package main

import (
	"bytes"
	"context"
	"crypto/rand"
	"crypto/tls"
	"encoding/binary"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"os"
	"sort"
	"time"

	"github.com/quic-go/quic-go"
)

const appQueueCapacity = 8
const appEnqueueDeadline = 80*time.Millisecond
type scenario struct { Name string; PCM profile; Path pathProfile }
var scenarios=[]scenario{
	{"44-16-local",profile{44100,16},pathProfile{0,0,true,0}},
	{"48-24-rtt50",profile{48000,24},pathProfile{25,25,true,0}},
	{"44-16-rtt140",profile{44100,16},pathProfile{70,70,true,0}},
	{"44-16-vary-ordered",profile{44100,16},pathProfile{25,70,true,0}},
	{"44-16-vary-reorder",profile{44100,16},pathProfile{25,70,false,0}},
	{"48-24-vary-loss",profile{48000,24},pathProfile{25,70,false,5}},
}
func config() *quic.Config {
	// Bounded control flow and conservative MTU, no QUIC resumption/0-RTT.
	return &quic.Config{EnableDatagrams:true,InitialPacketSize:1200,
		DisablePathMTUDiscovery:true,MaxIncomingStreams:1,
		MaxIncomingUniStreams:-1,InitialStreamReceiveWindow:32*1024,
		MaxStreamReceiveWindow:64*1024,InitialConnectionReceiveWindow:64*1024,
		MaxConnectionReceiveWindow:128*1024,HandshakeIdleTimeout:5*time.Second,
		MaxIdleTimeout:5*time.Second,Allow0RTT:false}
}
func putAll(w io.Writer,d []byte)error{
	n,err:=w.Write(d);if err!=nil{return err};if n!=len(d){return io.ErrShortWrite};return nil
}
func hello(p profile,count uint32)[]byte{
	a:=make([]byte,16);copy(a,"NHLO");a[4]=wireVersion;a[5]=rateCode(p.Rate);a[6]=byte(p.Bits);a[7]=channels
	binary.LittleEndian.PutUint16(a[8:10],framesPerPacket)
	binary.LittleEndian.PutUint32(a[12:16],count)
	return a
}
func validHello(h []byte,p profile,count uint32)bool{
	return p.valid()&&count>0&&count<=uint32(maxSeconds*p.Rate/framesPerPacket)&&bytes.Equal(h,hello(p,count))
}
type control struct{client,server *quic.Stream;epoch uint32}
func negotiate(ctx context.Context,client,server *quic.Conn,p profile,count uint32)(control,error){
	var out control
	for _,c:=range []*quic.Conn{client,server}{
		st:=c.ConnectionState()
		if !st.SupportsDatagrams.Local||!st.SupportsDatagrams.Remote||
			st.TLS.Version!=tls.VersionTLS13||st.TLS.NegotiatedProtocol!=alpn||st.Used0RTT||
			len(st.TLS.VerifiedChains)==0{
			return out,errors.New("required authenticated transport unavailable")
		}
	}
	cs,err:=client.OpenStreamSync(ctx);if err!=nil{return out,err}
	deadline:=time.Now().Add(4*time.Second);cs.SetDeadline(deadline)
	h:=hello(p,count)
	if err=putAll(cs,h);err!=nil{return out,err}
	ss,err:=server.AcceptStream(ctx);if err!=nil{return out,err}
	ss.SetDeadline(deadline)
	got:=make([]byte,len(h));if _,err=io.ReadFull(ss,got);err!=nil{return out,err}
	if !validHello(got,p,count){return out,errors.New("profile disagreement")}
	var nonce [4]byte
	if _,err=rand.Read(nonce[:]);err!=nil{return out,err}
	epoch:=binary.LittleEndian.Uint32(nonce[:])
	ack:=append(append([]byte("NOK!"),h...),nonce[:]...) // accepted exact profile
	if err=putAll(ss,ack);err!=nil{return out,err}
	got=make([]byte,len(ack));if _,err=io.ReadFull(cs,got);err!=nil || !bytes.Equal(got,ack){
		return out,errors.New("profile acknowledgement mismatch")
	}
	out=control{cs,ss,epoch}
	return out,nil
}
func (c control) start()error{
	// Explicit synthetic Start after profile agreement. A production viewer's
	// physical-device capture permission and UI action remain separate.
	d:=make([]byte,8);copy(d,"PLAY");binary.LittleEndian.PutUint32(d[4:],c.epoch)
	if err:=putAll(c.client,d);err!=nil{return err}
	buf:=make([]byte,len(d));if _,err:=io.ReadFull(c.server,buf);err!=nil||!bytes.Equal(buf,d){
		return errors.New("invalid Start")
	}
	copy(buf,"GO!!")
	if err:=putAll(c.server,buf);err!=nil{return err}
	if _,err:=io.ReadFull(c.client,d);err!=nil||!bytes.Equal(d,buf){
		return errors.New("invalid Start acknowledgement")
	}
	return nil
}
func waitUntil(ctx context.Context,deadline time.Time)bool{
	d:=time.Until(deadline);if d<=0{return ctx.Err()==nil}
	t:=time.NewTimer(d);defer t.Stop()
	select{case <-t.C:return ctx.Err()==nil;case <-ctx.Done():return false}
}
func nominalUS(p profile,seq uint32)uint64{return (uint64(seq)+1)*framesPerPacket*1_000_000/uint64(p.Rate)}

type sendInput struct{data []byte;captureUS uint64}
type producerStats struct{Generated,Admitted,QueueDrops,MaxQueued int}
func produce(ctx context.Context,origin time.Time,p profile,epoch uint32,seconds int,q chan<- sendInput)producerStats{
	defer close(q)
	var s producerStats
	var seq uint32
	for tick:=1;tick<=seconds*100;tick++{
		if !waitUntil(ctx,origin.Add(time.Duration(tick)*10*time.Millisecond)){break}
		due:=uint32(tick*p.Rate/100/framesPerPacket)
		for seq<due{
			// Capture batches follow a 10-ms source callback, while each packet's
			// nominal media timestamp comes from its last sample.
			captureUS:=nominalUS(p,seq)
			d:=sendInput{makeFrame(p,epoch,seq,captureUS),captureUS}
			s.Generated++
			select{case q<-d:
				s.Admitted++;if n:=len(q);n>s.MaxQueued{s.MaxQueued=n}
			default:s.QueueDrops++}
			seq++
		}
	}
	return s
}
type senderStats struct{QueuedByQUIC,APIDrops,AppExpired int;MaxSendCallMS float64}
func sendAudio(ctx context.Context,origin time.Time,q <-chan sendInput,conn *quic.Conn)senderStats{
	var s senderStats
	for v:=range q{
		if ctx.Err()!=nil{break}
		if time.Since(origin)-time.Duration(v.captureUS)*time.Microsecond>appEnqueueDeadline{
			s.AppExpired++;continue
		}
		before:=time.Now()
		err:=conn.SendDatagram(v.data)
		if ms:=float64(time.Since(before))/float64(time.Millisecond);ms>s.MaxSendCallMS{s.MaxSendCallMS=ms}
		if err!=nil{s.APIDrops++;if ctx.Err()!=nil{break}}else{s.QueuedByQUIC++}
	}
	return s
}
type latencyStats struct{ P50MS,P95MS,P99MS,MaxMS float64}
func latencies(v []time.Duration)latencyStats{
	if len(v)==0{return latencyStats{}}
	sort.Slice(v,func(i,j int)bool{return v[i]<v[j]})
	at:=func(p int)float64{
		i:=(p*len(v)+99)/100-1;if i<0{i=0}
		return float64(v[i])/float64(time.Millisecond)
	}
	return latencyStats{at(50),at(95),at(99),at(100)}
}
type receiveStats struct{
	Exact,Invalid,ReplayOrStale,Reordered,By150MS,By220MS int
	MaxArrivalGapMS float64
	Age latencyStats
}
func receiveAudio(ctx context.Context,origin time.Time,p profile,epoch,count uint32,c *quic.Conn)receiveStats{
	var s receiveStats
	var replay replayWindow
	var last time.Time
	ages:=make([]time.Duration,0,int(count))
	expected:=make([]byte,p.size()-headerSize)
	for{
		d,err:=c.ReceiveDatagram(ctx);if err!=nil{break}
		now:=time.Now()
		m,err:=parseFrame(d,p,epoch,count)
		if err!=nil||m.captureUS!=nominalUS(p,m.seq){s.Invalid++;continue}
		fillSynthetic(expected,p,m.seq)
		if !bytes.Equal(d[headerSize:],expected){s.Invalid++;continue}
		ok,oo:=replay.accept(m.seq);if !ok{s.ReplayOrStale++;continue}
		if oo{s.Reordered++}
		s.Exact++
		age:=now.Sub(origin)-time.Duration(m.captureUS)*time.Microsecond
		if age<0{age=0}
		ages=append(ages,age)
		if age<=150*time.Millisecond{s.By150MS++}
		if age<=220*time.Millisecond{s.By220MS++}
		if !last.IsZero(){if gap:=float64(now.Sub(last))/float64(time.Millisecond);gap>s.MaxArrivalGapMS{s.MaxArrivalGapMS=gap}}
		last=now
	}
	s.Age=latencies(ages)
	return s
}
type probeStats struct{ Planned, Sent, Received, Invalid int; RTT latencyStats; Error string}
func probes(ctx context.Context,origin time.Time,duration time.Duration,ctrl control)probeStats{
	const fullCount=171
	n:=int(duration/time.Second)*fullCount/8
	if n<1{n=1}
	end:=origin.Add(duration+3*time.Second)
	ctrl.client.SetDeadline(end);ctrl.server.SetDeadline(end)
	errReply:=make(chan error,1)
	go func(){
		defer ctrl.server.Close()
		buf:=make([]byte,16)
		for i:=0;i<n;i++{
			if _,err:=io.ReadFull(ctrl.server,buf);err!=nil{errReply<-err;return}
			if err:=putAll(ctrl.server,buf);err!=nil{errReply<-err;return}
		}
		errReply<-nil
	}()
	type writes struct{ n int; err error }
	written:=make(chan writes,1)
	go func(){
		defer ctrl.client.Close()
		buf:=make([]byte,16)
		s:=writes{}
		for i:=0;i<n;i++{
			if !waitUntil(ctx,origin.Add(time.Duration(i+1)*duration/time.Duration(n+1))){s.err=ctx.Err();break}
			binary.LittleEndian.PutUint64(buf[:8],uint64(i))
			binary.LittleEndian.PutUint64(buf[8:],uint64(time.Since(origin)))
			if err:=putAll(ctrl.client,buf);err!=nil{s.err=err;break};s.n++
		}
		written<-s
	}()
	s:=probeStats{Planned:n};times:=make([]time.Duration,0,n);buf:=make([]byte,16)
	for i:=0;i<n;i++{
		if _,err:=io.ReadFull(ctrl.client,buf);err!=nil{s.Error=err.Error();break}
		if seq:=binary.LittleEndian.Uint64(buf[:8]);seq!=uint64(i){s.Invalid++;continue}
		before:=time.Duration(binary.LittleEndian.Uint64(buf[8:]))
		elapsed:=time.Since(origin)-before
		if elapsed<0{s.Invalid++;continue}
		s.Received++;times=append(times,elapsed)
	}
	w:=<-written;s.Sent=w.n
	if w.err!=nil && s.Error==""{s.Error=w.err.Error()}
	if e:=<-errReply;e!=nil && s.Error==""{s.Error=e.Error()}
	s.RTT=latencies(times)
	return s
}
type result struct{
	Case string
	Profile string
	Seconds int
	Path pathProfile
	Producer producerStats
	Sender senderStats
	Receiver receiveStats
	Control probeStats
	Proxy proxyStats
	QUICRTTMS float64
	QUICCongestionWindow,QUICPacketsLost uint64
	MissingAtDrain int
}
type connResult struct{c *quic.Conn;err error}
func runCase(ca scenario,seconds int)(result,error){
	r:=result{Case:ca.Name,Profile:ca.PCM.label(),Seconds:seconds,Path:ca.Path}
	if seconds<1||seconds>maxSeconds||!ca.PCM.valid(){return r,errors.New("invalid case")}
	ctx,cancel:=context.WithTimeout(context.Background(),time.Duration(seconds+16)*time.Second);defer cancel()
	st,ct,err:=newTLS();if err!=nil{return r,err}
	ss,err:=loopSocket();if err!=nil{return r,err};defer ss.Close()
	cs,err:=loopSocket();if err!=nil{return r,err};defer cs.Close()
	px,err:=newProxy(ctx,cs.LocalAddr().(*net.UDPAddr),ss.LocalAddr().(*net.UDPAddr),ca.Path)
	if err!=nil{return r,err};defer px.Close()
	l,err:=quic.Listen(ss,st,config());if err!=nil{return r,err};defer l.Close()
	accepted:=make(chan connResult,1)
	go func(){v,e:=l.Accept(ctx);accepted<-connResult{v,e}}()
	client,err:=quic.Dial(ctx,cs,px.front.LocalAddr(),ct,config());if err!=nil{return r,err}
	defer client.CloseWithError(0,"lab end")
	sr:=<-accepted;if sr.err!=nil{return r,sr.err};server:=sr.c
	defer server.CloseWithError(0,"lab end")
	unblockDone:=make(chan struct{})
	defer close(unblockDone)
	go func(){
		select{case <-ctx.Done():client.CloseWithError(0,"lab deadline");server.CloseWithError(0,"lab deadline");case <-unblockDone:}
	}()
	count:=uint32(ca.PCM.Rate*seconds/framesPerPacket)
	ctrl,err:=negotiate(ctx,client,server,ca.PCM,count);if err!=nil{return r,err}
	// Fail closed: no datagrams are generated by the lab before explicit Start.
	pre,stopPre:=context.WithTimeout(ctx,150*time.Millisecond)
	_,preErr:=client.ReceiveDatagram(pre);stopPre()
	if !errors.Is(preErr,context.DeadlineExceeded){return r,fmt.Errorf("unexpected pre-Start result: %v",preErr)}
	if err=ctrl.start();err!=nil{return r,err}
	px.lossActive.Store(true)
	origin:=time.Now()
	q:=make(chan sendInput,appQueueCapacity)
	produced:=make(chan producerStats,1); sent:=make(chan senderStats,1); received:=make(chan receiveStats,1); controls:=make(chan probeStats,1)
	rxCtx,stopRx:=context.WithCancel(ctx);defer stopRx()
	go func(){received<-receiveAudio(rxCtx,origin,ca.PCM,ctrl.epoch,count,client)}()
	go func(){sent<-sendAudio(ctx,origin,q,server)}()
	go func(){produced<-produce(ctx,origin,ca.PCM,ctrl.epoch,seconds,q)}()
	go func(){controls<-probes(ctx,origin,time.Duration(seconds)*time.Second,ctrl)}()
	r.Producer=<-produced;r.Sender=<-sent
	// Drain in bounded time to account for datagrams queued inside QUIC. The
	// deadline counters expose late delivery rather than calling it playable.
	waitUntil(ctx,time.Now().Add(800*time.Millisecond))
	stopRx();r.Receiver=<-received;r.Control=<-controls
	r.Proxy=px.stats();s:=server.ConnectionStats()
	r.QUICRTTMS=float64(s.SmoothedRTT)/float64(time.Millisecond)
	r.QUICCongestionWindow=s.CongestionWindow;r.QUICPacketsLost=s.PacketsLost
	r.MissingAtDrain=r.Producer.Generated-r.Receiver.Exact
	if ctx.Err()!=nil{return r,ctx.Err()}
	if r.Producer.Generated!=int(count)||r.Receiver.Invalid!=0||r.Receiver.ReplayOrStale!=0||r.Control.Invalid!=0||
		r.Control.Received!=r.Control.Planned||r.Control.Sent!=r.Control.Planned||r.Control.Error!=""||
		r.Proxy.QueueDrops!=0||r.Proxy.Oversize!=0||r.Proxy.Unexpected!=0{
		return r,errors.New("lab integrity/control/proxy assertion failed")
	}
	return r,nil
}
func main(){
	seconds:=flag.Int("seconds",8,"synthetic duration per case (1-30 seconds)")
	quick:=flag.Bool("quick",false,"only local and reordered no-loss cases")
	worker:=flag.String("aoo-worker","","run the isolated AOO bridge executable instead of raw PCM cases")
	flag.Parse()
	if *worker!="" {
		for i,c:=range secureCases{
			if *quick&&i!=0&&i!=2{continue}
			r,err:=runSecureCase(c,*seconds,*worker)
			b,_:=json.Marshal(r);fmt.Println("AOO_SECURE",string(b))
			if err!=nil{fmt.Fprintln(os.Stderr,c.Name,err);os.Exit(1)}
		}
		return
	}
	for i,c:=range scenarios{
		if *quick&&i!=0&&i!=4{continue}
		r,err:=runCase(c,*seconds)
		b,_:=json.Marshal(r);fmt.Println(string(b))
		if err!=nil{fmt.Fprintln(os.Stderr,c.Name,err);os.Exit(1)}
		if i==0 && r.Receiver.Exact < (r.Producer.Generated*95+99)/100{
			fmt.Fprintln(os.Stderr,"loopback delivery below 95% baseline");os.Exit(1)
		}
	}
}
