// SPDX-License-Identifier: AGPL-3.0-or-later
package main

import (
	"container/heap"
	"context"
	"fmt"
	"math/rand"
	"net"
	"sync"
	"sync/atomic"
	"time"
)

type pathProfile struct {
	MinMS, MaxMS int
	KeepOrder bool
	LossPermille int
}
type delayedPacket struct { due time.Time; data []byte; dst *net.UDPAddr }
type packetHeap []delayedPacket
func (h packetHeap) Len() int{return len(h)}
func (h packetHeap) Less(i,j int)bool{return h[i].due.Before(h[j].due)}
func (h packetHeap) Swap(i,j int){h[i],h[j]=h[j],h[i]}
func(h *packetHeap) Push(x any){*h=append(*h,x.(delayedPacket))}
func(h *packetHeap) Pop()any{
	a:=*h;n:=len(a);x:=a[n-1];a[n-1]=delayedPacket{};*h=a[:n-1];return x
}
// Both directions are loopback-only. A bounded delay proxy manipulates encrypted
// QUIC datagrams (not the PCM payload) in reproducible seeded conditions.
type proxyStats struct{ Seen, Forwarded, InjectedLoss, QueueDrops, Oversize, Unexpected uint64 }
type delayProxy struct {
	front,back *net.UDPConn
	client,server *net.UDPAddr
	prof pathProfile
	ctx context.Context
	cancel context.CancelFunc
	wg sync.WaitGroup
	lossActive atomic.Bool
	seen,forwarded,loss,queueDrops,oversize,unexpected atomic.Uint64
}
func loopSocket()(*net.UDPConn,error){
	return net.ListenUDP("udp4",&net.UDPAddr{IP:net.IPv4(127,0,0,1)})
}
func newProxy(parent context.Context,client,server *net.UDPAddr,prof pathProfile)(*delayProxy,error){
	if !client.IP.IsLoopback() || !server.IP.IsLoopback() || prof.MinMS<0 || prof.MaxMS<prof.MinMS || prof.MaxMS>150 || prof.LossPermille<0 || prof.LossPermille>50 {
		return nil,fmt.Errorf("unsafe lab proxy parameters")
	}
	f,e:=loopSocket();if e!=nil{return nil,e}
	b,e:=loopSocket();if e!=nil{f.Close();return nil,e}
	ctx,cancel:=context.WithCancel(parent)
	p:=&delayProxy{front:f,back:b,client:client,server:server,prof:prof,ctx:ctx,cancel:cancel}
	p.direction(f,b,client,server,711)
	p.direction(b,f,server,client,1771)
	return p,nil
}
func (p *delayProxy) Close(){p.cancel();p.front.Close();p.back.Close();p.wg.Wait()}
func(p *delayProxy) stats()proxyStats{
	return proxyStats{p.seen.Load(),p.forwarded.Load(),p.loss.Load(),p.queueDrops.Load(),p.oversize.Load(),p.unexpected.Load()}
}
func(p *delayProxy) direction(in,out *net.UDPConn,expected,dest *net.UDPAddr,seed int64){
	const maxDelaySlots=1024
	q:=make(chan delayedPacket,128)
	p.wg.Add(2)
	go func(){
		defer p.wg.Done()
		// 2049 detects truncated/datagrams > 2048; QUIC is configured to 1200.
		buf:=make([]byte,2049)
		rng:=rand.New(rand.NewSource(seed))
		var last time.Time
		for {
			n,addr,err:=in.ReadFromUDP(buf)
			if err!=nil{return}
			if !addr.IP.Equal(expected.IP)||addr.Port!=expected.Port{
				p.unexpected.Add(1);continue
			}
			p.seen.Add(1)
			if n>2048{p.oversize.Add(1);continue}
			if p.lossActive.Load() && p.prof.LossPermille>0 && rng.Intn(1000)<p.prof.LossPermille{
				p.loss.Add(1);continue
			}
			d:=p.prof.MinMS
			if p.prof.MaxMS>d {d+=rng.Intn(p.prof.MaxMS-d+1)}
			due:=time.Now().Add(time.Duration(d)*time.Millisecond)
			if p.prof.KeepOrder && !due.After(last){due=last.Add(time.Microsecond)}
			last=due
			packet:=delayedPacket{due,append([]byte(nil),buf[:n]...),dest}
			select{case q<-packet:case <-p.ctx.Done():return;default:p.queueDrops.Add(1)}
		}
	}()
	go func(){
		defer p.wg.Done()
		h:=packetHeap{}; heap.Init(&h)
		for{
			if len(h)==0{
				select{case v:=<-q:heap.Push(&h,v);case <-p.ctx.Done():return}
				continue
			}
			wait:=time.Until(h[0].due)
			if wait<=0{
				x:=heap.Pop(&h).(delayedPacket)
				if _,err:=out.WriteToUDP(x.data,x.dst);err==nil{p.forwarded.Add(1)}
				continue
			}
			timer:=time.NewTimer(wait)
			select{
			case <-timer.C:
			case v:=<-q:
				timer.Stop()
				if len(h)<maxDelaySlots{heap.Push(&h,v)}else{p.queueDrops.Add(1)}
			case <-p.ctx.Done():timer.Stop();return
			}
		}
	}()
}
