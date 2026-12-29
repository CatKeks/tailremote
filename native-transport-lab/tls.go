// SPDX-License-Identifier: AGPL-3.0-or-later
package main

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"crypto/x509/pkix"
	"math/big"
	"time"
)

const alpn = "tailremote-native-audio-lab/1"
const serverName = "studio-lab.invalid"

// The test generates a private ephemeral CA and exactly one server and client
// certificate in process memory. No public PKI, key export, password, trust
// bypass, 0-RTT or global account is involved. Production pairing is separate.
func newTLS() (*tls.Config,*tls.Config,error) {
	now:=time.Now()
	caKey,err:=ecdsa.GenerateKey(elliptic.P256(),rand.Reader)
	if err!=nil {return nil,nil,err}
	ca:=&x509.Certificate{
		SerialNumber:big.NewInt(1), Subject:pkix.Name{CommonName:"loopback native media lab CA"},
		NotBefore:now.Add(-time.Minute), NotAfter:now.Add(time.Hour),
		KeyUsage:x509.KeyUsageCertSign|x509.KeyUsageDigitalSignature,
		BasicConstraintsValid:true, IsCA:true, MaxPathLenZero:true,
	}
	caDER,err:=x509.CreateCertificate(rand.Reader,ca,ca,&caKey.PublicKey,caKey)
	if err!=nil{return nil,nil,err}
	caCert,err:=x509.ParseCertificate(caDER)
	if err!=nil{return nil,nil,err}
	roots:=x509.NewCertPool(); roots.AddCert(caCert)
	issue:=func(serial int64, usage x509.ExtKeyUsage, name string)(tls.Certificate,error){
		key,err:=ecdsa.GenerateKey(elliptic.P256(),rand.Reader)
		if err!=nil{return tls.Certificate{},err}
		t:=&x509.Certificate{SerialNumber:big.NewInt(serial),Subject:pkix.Name{CommonName:name},
			NotBefore:now.Add(-time.Minute),NotAfter:now.Add(time.Hour),
			KeyUsage:x509.KeyUsageDigitalSignature,ExtKeyUsage:[]x509.ExtKeyUsage{usage}}
		if usage==x509.ExtKeyUsageServerAuth{t.DNSNames=[]string{serverName}}
		der,err:=x509.CreateCertificate(rand.Reader,t,caCert,&key.PublicKey,caKey)
		return tls.Certificate{Certificate:[][]byte{der,caDER},PrivateKey:key},err
	}
	serverCert,err:=issue(2,x509.ExtKeyUsageServerAuth,serverName)
	if err!=nil{return nil,nil,err}
	clientCert,err:=issue(3,x509.ExtKeyUsageClientAuth,"lab-client")
	if err!=nil{return nil,nil,err}
	s:=&tls.Config{MinVersion:tls.VersionTLS13,NextProtos:[]string{alpn},
		Certificates:[]tls.Certificate{serverCert},ClientAuth:tls.RequireAndVerifyClientCert,
		ClientCAs:roots,SessionTicketsDisabled:true}
	c:=&tls.Config{MinVersion:tls.VersionTLS13,NextProtos:[]string{alpn},
		Certificates:[]tls.Certificate{clientCert},RootCAs:roots,
		ServerName:serverName,SessionTicketsDisabled:true}
	return s,c,nil
}
