// SPDX-License-Identifier: AGPL-3.0-or-later
//! Mutually authenticated loopback TLS 1.3, private ephemeral per-test CA.
//! No public listener, trust bypass, unauthenticated peer or 0-RTT.
use anyhow::{anyhow,bail,Result};
use quinn::{ClientConfig,ServerConfig,TransportConfig,VarInt,Connection,Endpoint};
use quinn::crypto::rustls::{QuicClientConfig,QuicServerConfig,HandshakeData};
use rcgen::{BasicConstraints,CertificateParams,ExtendedKeyUsagePurpose,IsCa,KeyPair,KeyUsagePurpose,DnType};
use rustls::{RootCertStore,pki_types::{CertificateDer,PrivatePkcs8KeyDer,PrivateKeyDer},server::WebPkiClientVerifier};
use std::sync::Arc;
#[cfg(test)] use std::time::Duration;
use crate::scheduler::QUINN_BUFFER;
pub const NAME:&str="studio-quinn-lab.invalid";
const ALPN:&[u8]=b"tailremote-native-quinn-lab/1";

struct Identity{cert:CertificateDer<'static>,key:Vec<u8>}
pub struct Material{ca:CertificateDer<'static>,server:Identity,client:Identity}
impl Identity{fn key(&self)->PrivateKeyDer<'static>{PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key.clone()))}}
impl Material{
 pub fn new()->Result<Self>{
  let ca_key=KeyPair::generate()?;let mut params=CertificateParams::new(Vec::<String>::new())?;
  params.distinguished_name.push(DnType::CommonName,"ephemeral loopback test CA");
  params.is_ca=IsCa::Ca(BasicConstraints::Constrained(0));
  params.key_usages=vec![KeyUsagePurpose::KeyCertSign,KeyUsagePurpose::DigitalSignature];
  let ca=params.self_signed(&ca_key)?;
  let issue=|server:bool|->Result<Identity>{
   let key=KeyPair::generate()?;
   let mut p=CertificateParams::new(if server{vec![NAME.to_string()]}else{Vec::new()})?;
   p.distinguished_name.push(DnType::CommonName,if server{NAME}else{"studio-lab-client"});
   p.key_usages=vec![KeyUsagePurpose::DigitalSignature];
   p.extended_key_usages=vec![if server{ExtendedKeyUsagePurpose::ServerAuth}else{ExtendedKeyUsagePurpose::ClientAuth}];
   let cert=p.signed_by(&key,&ca,&ca_key)?;
   Ok(Identity{cert:cert.der().clone(),key:key.serialize_der()})
  };
  Ok(Self{ca:ca.der().clone(),server:issue(true)?,client:issue(false)?})
 }
 fn roots(&self)->Result<RootCertStore>{let mut r=RootCertStore::empty();r.add(self.ca.clone())?;Ok(r)}
 /// Export only server credentials via the inherited anonymous stdin pipe.
 /// Never serialize the client private key or log/store these bytes.
 pub fn server_bundle(&self)->[Vec<u8>;3]{
  [self.ca.as_ref().to_vec(),self.server.cert.as_ref().to_vec(),self.server.key.clone()]
 }
 pub fn server_config(&self,reorder_tolerant:bool)->Result<ServerConfig>{
  server_config_from_bundle(self.server_bundle(),reorder_tolerant)
 }
 pub fn client_config(&self,identity:Option<&Self>,reorder_tolerant:bool)->Result<ClientConfig>{
  let b=rustls::ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
   .with_root_certificates(self.roots()?);
  let mut tls=if let Some(m)=identity{b.with_client_auth_cert(vec![m.client.cert.clone()],m.client.key())?}else{b.with_no_client_auth()};
  tls.alpn_protocols=vec![ALPN.to_vec()];tls.enable_early_data=false;tls.resumption=rustls::client::Resumption::disabled();
  let mut c=ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?));
  c.transport_config(Arc::new(transport(reorder_tolerant)));Ok(c)
 }
}
/// Import private ephemeral server credentials from the parent process.
pub fn server_config_from_bundle(bundle:[Vec<u8>;3],reorder_tolerant:bool)->Result<ServerConfig>{
 let [ca,cert,key]=bundle;
 if [ca.len(),cert.len(),key.len()].into_iter().any(|n|n==0||n>16384){bail!("ephemeral identity bundle length")}
 let mut roots=RootCertStore::empty();roots.add(CertificateDer::from(ca))?;
 let verifier=WebPkiClientVerifier::builder(Arc::new(roots)).build()?;
 let mut tls=rustls::ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
  .with_client_cert_verifier(verifier).with_single_cert(vec![CertificateDer::from(cert)],PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)))?;
 tls.alpn_protocols=vec![ALPN.to_vec()];tls.max_early_data_size=0;tls.send_tls13_tickets=0;
 let mut c=ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls)?));
 c.transport_config(Arc::new(transport(reorder_tolerant)));Ok(c)
}
fn transport(reorder_tolerant:bool)->TransportConfig{
 let mut t=TransportConfig::default();
 t.max_concurrent_bidi_streams(VarInt::from_u32(1)).max_concurrent_uni_streams(VarInt::from_u32(0))
  .stream_receive_window(VarInt::from_u32(32*1024)).receive_window(VarInt::from_u32(64*1024)).send_window(64*1024)
  .datagram_send_buffer_size(QUINN_BUFFER).datagram_receive_buffer_size(Some(128*1024))
  .initial_mtu(1200).mtu_discovery_config(None).enable_segmentation_offload(false)
  .max_idle_timeout(Some(VarInt::from_u32(5000).into()));
 // In the explicitly labelled experimental comparator, allow a deeper
 // packet reorder window and a later time-loss threshold. This does not
 // disable either RFC loss detection or congestion control. Delayed real
 // loss recovery is a tradeoff we measure in the reliable probes.
 if reorder_tolerant{t.packet_threshold(64).time_threshold(2.0);}
 t
}
pub fn verify(c:&Connection)->Result<()>{
 if c.peer_identity().is_none(){bail!("peer certificate unavailable")}
 let h=c.handshake_data().ok_or_else(||anyhow!("TLS handshake data unavailable"))?;
 let h=h.downcast::<HandshakeData>().map_err(|_|anyhow!("wrong TLS provider"))?;
 if h.protocol.as_deref()!=Some(ALPN){bail!("wrong ALPN")}
 if c.max_datagram_size().unwrap_or(0)<1040{bail!("required datagram size unavailable")}
 Ok(())
}
pub fn loop_endpoints(m:&Material,reorder_tolerant:bool)->Result<(Endpoint,Endpoint)>{
 let s=Endpoint::server(m.server_config(reorder_tolerant)?,"127.0.0.1:0".parse()?)?;
 let mut c=Endpoint::client("127.0.0.1:0".parse()?)?;
 c.set_default_client_config(m.client_config(Some(m),reorder_tolerant)?);Ok((s,c))
}
#[cfg(test)]
mod tests{
 use super::*;
 async fn assert_rejected(server:&Material,trust:&Material,id:Option<&Material>){
  let s=Endpoint::server(server.server_config(false).unwrap(),"127.0.0.1:0".parse().unwrap()).unwrap();
  let mut c=Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
  c.set_default_client_config(trust.client_config(id,false).unwrap());
  let addr=s.local_addr().unwrap();
  let both=tokio::time::timeout(Duration::from_secs(5),async{
   tokio::join!(async{s.accept().await.unwrap().await},async{c.connect(addr,NAME).unwrap().await})
  }).await;
  // The server must never yield a successful authorized session even if
  // the client temporarily sees a completed server flight before rejection.
  assert!(both.is_ok(),"authentication rejection must be bounded");
  let (server_result,_client_result)=both.unwrap();assert!(server_result.is_err());
 }
 #[tokio::test]async fn rejects_untrusted_or_absent_client(){
  let a=Material::new().unwrap();let b=Material::new().unwrap();
  assert_rejected(&a,&a,None).await;assert_rejected(&a,&a,Some(&b)).await;
 }
 #[tokio::test]async fn rejects_untrusted_server(){
  let a=Material::new().unwrap();let b=Material::new().unwrap();
  assert_rejected(&a,&b,Some(&a)).await;
 }
}
