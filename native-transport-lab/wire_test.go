// SPDX-License-Identifier: AGPL-3.0-or-later
package main

import(
	"bytes"
	"testing"
	"context"
	"errors"
	"time"
	"github.com/quic-go/quic-go"
)

func TestWireAllFormats(t *testing.T){
	for _,p:=range []profile{{44100,16},{48000,16},{44100,24},{48000,24}}{
		b:=makeFrame(p,7,42,nominalUS(p,42))
		m,e:=parseFrame(b,p,7,100)
		if e!=nil||m.seq!=42||m.position!=42*framesPerPacket{t.Fatalf("%v %v %v",p,m,e)}
		expected:=make([]byte,p.size()-headerSize);fillSynthetic(expected,p,42)
		if !bytes.Equal(b[headerSize:],expected){t.Fatal("payload differs")}
		for _,idx:=range []int{0,4,5,6,7,8,12,16,32,34,35}{
			x:=append([]byte(nil),b...); x[idx]^=0xff
			if _,e=parseFrame(x,p,7,100);e==nil{t.Fatalf("bad byte %d accepted",idx)}
		}
		if _,e=parseFrame(b[:len(b)-1],p,7,100);e==nil{t.Fatal("short accepted")}
		if _,e=parseFrame(b,p,8,100);e==nil{t.Fatal("old epoch accepted")}
	}
}
func TestReplayBound(t *testing.T){
	var w replayWindow
	for _,s:=range []uint32{0,2,1,3,259}{
		if ok,_:=w.accept(s);!ok{t.Fatalf("valid %d rejected",s)}
	}
	for _,s:=range []uint32{0,1,3,259}{
		if ok,_:=w.accept(s);ok{t.Fatalf("old or repeat %d",s)}
	}
	if ok,oo:=w.accept(258);!ok||!oo{t.Fatal("bounded reorder rejected")}
}
func TestProfileStrict(t *testing.T){
	p:=profile{44100,16};h:=hello(p,400)
	if !validHello(h,p,400)||validHello(h,profile{48000,16},400)||validHello(h,p,401){t.Fatal("profile contract")}
}
func TestUntrustedClientAndNoCert(t *testing.T){
	s,c,e:=newTLS();if e!=nil{t.Fatal(e)}
	otherS,otherC,e:=newTLS();_ = otherS;if e!=nil{t.Fatal(e)}
	for _,kind:=range []string{"wrong-ca","no-cert","wrong-server"}{
		t.Run(kind,func(t *testing.T){
			cfg:=c.Clone()
			switch kind{
			case "wrong-ca":cfg.Certificates=otherC.Certificates
			case "no-cert":cfg.Certificates=nil
			case "wrong-server":cfg.RootCAs=otherC.RootCAs
			}
			ctx,cancel:=context.WithTimeout(context.Background(),1200*time.Millisecond);defer cancel()
			l,e:=quic.ListenAddr("127.0.0.1:0",s,config());if e!=nil{t.Fatal(e)};defer l.Close()
			done:=make(chan error,1)
			go func(){
				server,err:=l.Accept(ctx)
				if err!=nil{done<-err;return}
				server.CloseWithError(1,"unauthorized test")
				done<-errors.New("untrusted connection accepted")
			}()
			v,e:=quic.DialAddr(ctx,l.Addr().String(),cfg,config())
			if v!=nil{defer v.CloseWithError(0,"test end")}
			_ = e // Client API completion alone does not assert server authentication.
			if got:=<-done;!errors.Is(got,context.DeadlineExceeded){t.Fatalf("unexpected server accept result: %v",got)}
		})
	}
}
