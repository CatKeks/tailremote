// SPDX-License-Identifier: AGPL-3.0-or-later
// Experimental loopback-only native PCM transport. This is not Studio PCM v2.
package main

import (
	"encoding/binary"
	"errors"
	"fmt"
)

const (
	wireVersion = 1
	headerSize = 36
	framesPerPacket = 120
	channels = 2
	replaySize = 256
	maxSeconds = 30
)
type profile struct { Rate, Bits int }
func (p profile) valid() bool {
	return (p.Rate == 44100 || p.Rate == 48000) && (p.Bits == 16 || p.Bits == 24)
}
func (p profile) size() int { return headerSize + framesPerPacket*channels*p.Bits/8 }
func (p profile) label() string { return fmt.Sprintf("%d-%d",p.Rate,p.Bits) }
func rateCode(rate int) byte {
	if rate==44100 {return 1}; if rate==48000 {return 2}; return 0
}
type frameMeta struct { epoch, seq uint32; position, captureUS uint64 }
var errFrame = errors.New("invalid PCM frame")

// All samples are artificial integer patterns, not audio content from a user.
// The exact little-endian bytes exercise both channels and the lower 24-bit precision.
func fillSynthetic(dst []byte, p profile, seq uint32) {
	w := p.Bits/8
	for i:=0; i<framesPerPacket*channels; i++ {
		x := (uint32(seq)*framesPerPacket*channels+uint32(i)+1)*0x9e3779b1
		x ^= x >> 13
		x *= 0x85ebca6b
		x ^= x >> 16
		for j:=0; j<w; j++ { dst[i*w+j]=byte(x>>uint(j*8)) }
	}
}
func makeFrame(p profile, epoch, seq uint32, captureUS uint64) []byte {
	d := make([]byte,p.size())
	copy(d[:4],"TRND"); d[4]=wireVersion; d[5]=rateCode(p.Rate); d[6]=byte(p.Bits); d[7]=channels
	binary.LittleEndian.PutUint32(d[8:12],epoch)
	binary.LittleEndian.PutUint32(d[12:16],seq)
	binary.LittleEndian.PutUint64(d[16:24],uint64(seq)*framesPerPacket)
	binary.LittleEndian.PutUint64(d[24:32],captureUS)
	binary.LittleEndian.PutUint16(d[32:34],framesPerPacket)
	fillSynthetic(d[headerSize:],p,seq)
	return d
}
func parseFrame(d []byte,p profile,epoch uint32,maxSeq uint32) (frameMeta,error) {
	var m frameMeta
	if !p.valid() || len(d)!=p.size() || string(d[:4])!="TRND" || d[4]!=wireVersion ||
		d[5]!=rateCode(p.Rate) || d[6]!=byte(p.Bits) || d[7]!=channels ||
		binary.LittleEndian.Uint16(d[32:34])!=framesPerPacket || d[34]!=0 || d[35]!=0 {
		return m,errFrame
	}
	m=frameMeta{binary.LittleEndian.Uint32(d[8:12]),binary.LittleEndian.Uint32(d[12:16]),
		binary.LittleEndian.Uint64(d[16:24]),binary.LittleEndian.Uint64(d[24:32])}
	if m.epoch!=epoch || m.seq>=maxSeq || m.position!=uint64(m.seq)*framesPerPacket ||
		m.captureUS>uint64((maxSeconds+1)*1_000_000) {
		return frameMeta{},errFrame
	}
	return m,nil
}
// QUIC authenticates and rejects replayed encrypted packets. This additionally
// rejects duplicate or out-of-window media sequence numbers within one session.
// seq never wraps in the lab (session duration capped at 30 s). A production
// epoch change requires authenticated negotiation instead of resetting on data.
type replayWindow struct {
	highest uint32
	started bool
	slots [replaySize]uint32 // seq+1 sentinel
}
func (r *replayWindow) accept(seq uint32) (ok,reordered bool) {
	if seq==^uint32(0) {return false,false}
	if r.started && seq<r.highest && r.highest-seq>=replaySize {return false,false}
	idx:=seq%replaySize
	if r.slots[idx]==seq+1 {return false,false}
	r.slots[idx]=seq+1
	reordered=r.started && seq<r.highest
	if !r.started || seq>r.highest {r.highest=seq;r.started=true}
	return true,reordered
}
