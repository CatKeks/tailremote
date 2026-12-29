package main
import("testing";"time")
func TestAooEnvelope(t *testing.T){
 o:=newOracle(16)
 d:=mediaEncode(aooForward,77,2,123,[]byte{1,2,3,4})
 m,e:=mediaParse(d,77,o.max);if e!=nil||!o.add(m)||!o.verify(m){t.Fatal("valid envelope")}
 if o.add(m){t.Fatal("duplicate sequence registered")}
 if _,e=mediaParse(d,78,o.max);e==nil{t.Fatal("wrong epoch accepted")}
 x:=append([]byte(nil),d...);x[mediaHeader]^=1
 m,e=mediaParse(x,77,o.max);if e!=nil||o.verify(m){t.Fatal("modified payload passed oracle")}
 x=append([]byte(nil),d...);x[6]=1
 if _,e=mediaParse(x,77,o.max);e==nil{t.Fatal("nonzero reserved")}
 if _,e=mediaParse(d[:mediaHeader],77,o.max);e==nil{t.Fatal("empty accepted")}
}
func TestAooPriorityDeadline(t *testing.T){
 origin:=time.Now()
 q:=newQueue(true)
 q.push(mediaPacket{kind:videoKind,seq:1})
 q.push(mediaPacket{kind:aooForward,seq:2})
 p,ok,_:=q.pop(origin,true);if !ok||p.kind!=aooForward{t.Fatal("audio priority")}
 if _,ok,_=q.pop(origin,false);ok{t.Fatal("video budget ignored")}
 p,ok,_=q.pop(origin,true);if !ok||p.kind!=videoKind{t.Fatal("video missing")}
 for i:=0;i<10;i++{q.push(mediaPacket{kind:aooForward,seq:uint32(i)})}
 if s:=q.report();s.MaxDepth>8||s.Evicted[aooForward]!=2{t.Fatalf("queue bounds %+v",s)}
 p,ok,_=q.pop(origin,true);if !ok||p.seq!=2{t.Fatal("oldest not evicted")}
 if _,ok,_=q.pop(origin.Add(-time.Second),true);ok{t.Fatal("stale admitted")}
 if q.report().Expired[aooForward]!=7{t.Fatal("expiry not counted")}
 if videoBudget(20000,100*time.Millisecond,profile{44100,16})!=0{t.Fatal("reserved audio budget ignored")}
 if videoBudget(100000,100*time.Millisecond,profile{44100,16})<=0{t.Fatal("spare capacity unavailable")}
}
