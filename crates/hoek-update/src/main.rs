//! Manual, authenticated Hoek updater. No trusted config => fail closed.
use ed25519_dalek::{Signature, VerifyingKey};
use reqwest::{blocking::{Client,Response},header::{HeaderValue, ACCEPT, AUTHORIZATION, LOCATION},redirect::Policy, Url};
use serde::Deserialize;
use sha2::{Digest,Sha256};
use std::{collections::BTreeMap,env,fs,io::{self,Read,Write},path::{Path,PathBuf},time::Duration};

const MAX_INSTALLER:u64=512*1024*1024;
const MAX_MANIFEST:u64=8*1024;
const TOKEN_ENV:&str="HOEK_GITHUB_TOKEN";
type Result<T>=std::result::Result<T,String>;

fn hex<const N:usize>(s:&str)->Result<[u8;N]>{
    if s.len()!=2*N||!s.is_ascii(){return Err("Invalid hex length".into());}
    let mut result=[0;N];
    for(i,pair)in s.as_bytes().chunks_exact(2).enumerate(){
        let digit=|c:u8|match c{b'0'..=b'9'=>Ok(c-b'0'),b'a'..=b'f'=>Ok(c-b'a'+10),_=>Err("Invalid lowercase hex")};
        result[i]=digit(pair[0])?*16+digit(pair[1])?;
    }
    Ok(result)
}
#[derive(Clone,Copy,Eq,PartialEq,Ord,PartialOrd,Debug)]
struct Version([u32;3]);
impl Version{
    fn parse(s:&str)->Result<Self>{
        let parts:Vec<_>=s.split('.').collect();
        if parts.len()!=3{return Err("Expected stable major.minor.patch version".into());}
        let mut v=[0;3];
        for(i,p)in parts.iter().enumerate(){
            if p.is_empty()||(p.len()>1&&p.starts_with('0'))||!p.bytes().all(|b|b.is_ascii_digit()){return Err("Malformed version".into());}
            v[i]=p.parse().map_err(|_|"Version component too large")?;
        }
        Ok(Self(v))
    }
}
impl std::fmt::Display for Version{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{write!(f,"{}.{}.{}",self.0[0],self.0[1],self.0[2])}
}
fn validate_url(u:&Url)->Result<()>{
    if u.scheme()!="https"||u.host_str().is_none()||u.port_or_known_default()!=Some(443)||u.password().is_some()||!u.username().is_empty()||u.fragment().is_some(){
        return Err("Only HTTPS URLs without embedded credentials or fragments are accepted".into());
    }
    Ok(())
}
fn https(s:&str)->Result<Url>{let u=Url::parse(s).map_err(|_|"Invalid HTTPS URL")?;validate_url(&u)?;Ok(u)}
fn valid_repo(s:&str)->bool{
    let p:Vec<_>=s.split('/').collect();
    p.len()==2&&p.iter().all(|s|!s.is_empty()&&*s!="."&&*s!=".."&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b'.')))
}
enum Feed{Github(String),Public{manifest:Url,signature:Url}}
struct Config{feed:Feed,key:VerifyingKey}
impl Config{
    fn parse(text:&str)->Result<Self>{
        let mut fields=BTreeMap::new();
        for line in text.lines(){
            let line=line.trim();
            if line.is_empty()||line.starts_with('#'){continue;}
            let(k,v)=line.split_once('=').ok_or("Malformed update config")?;
            if !matches!(k,"github_repo"|"manifest_url"|"signature_url"|"public_key_hex")||fields.insert(k,v.trim()).is_some(){return Err("Invalid or duplicate update config field".into());}
        }
        let key=VerifyingKey::from_bytes(&hex(fields.remove("public_key_hex").ok_or("No trusted public key")?)?).map_err(|_|"Invalid trusted public key")?;
        if key.is_weak(){return Err("Weak Ed25519 public key".into());}
        let feed=if let Some(repo)=fields.remove("github_repo"){
            if !valid_repo(repo){return Err("Expected github_repo=owner/name".into());}
            Feed::Github(repo.to_string())
        }else{Feed::Public{manifest:https(fields.remove("manifest_url").ok_or("Missing manifest_url")?)?,signature:https(fields.remove("signature_url").ok_or("Missing signature_url")?)?}};
        if !fields.is_empty(){return Err("Mixed update feed modes".into());}Ok(Self{feed,key})
    }
}
struct Manifest{version:Version,asset:String,size:u64,digest:[u8;32]}
impl Manifest{
    fn verify(bytes:&[u8],sig:&[u8],key:&VerifyingKey)->Result<Self>{
        let sig_text=std::str::from_utf8(sig).map_err(|_|"Invalid signature encoding")?;
        let sig=Signature::from_bytes(&hex(sig_text.strip_suffix('\n').unwrap_or(sig_text))?);
        key.verify_strict(bytes,&sig).map_err(|_|"Untrusted release signature")?;
        let text=std::str::from_utf8(bytes).map_err(|_|"Invalid manifest encoding")?;
        let text=text.strip_suffix('\n').ok_or("Missing manifest terminator")?;
        let fields:Vec<_>=text.split('\n').collect();
        if fields.len()!=5||fields[0]!="schema=1"{return Err("Unsupported manifest schema".into());}
        let version=Version::parse(fields[1].strip_prefix("version=").ok_or("Missing version")?)?;
        let asset=fields[2].strip_prefix("asset_url=").ok_or("Missing asset")?;
        let size:u64=fields[3].strip_prefix("size=").ok_or("Missing size")?.parse().map_err(|_|"Invalid installer size")?;
        if size==0||size>MAX_INSTALLER||asset.is_empty()||asset.chars().any(|c|c.is_control()){return Err("Invalid installer asset or size".into());}
        let digest=hex(fields[4].strip_prefix("sha256=").ok_or("Missing digest")?)?;
        Ok(Self{version,asset:asset.into(),size,digest})
    }
    fn newer_than(&self,current:Version)->Result<bool>{if self.version<current{Err("Refusing rollback to earlier release".into())}else{Ok(self.version>current)}}
}
#[derive(Deserialize)]
struct Release{draft:bool,prerelease:bool,tag_name:String,assets:Vec<Asset>}
#[derive(Deserialize)]
struct Asset{name:String,id:u64,size:u64}
impl Release{
    fn asset(&self,name:&str)->Result<&Asset>{
        let mut found=self.assets.iter().filter(|a|a.name==name);
        let first=found.next().ok_or("Release missing required asset")?;
        if found.next().is_some()||first.id==0{return Err("Ambiguous release asset".into());}Ok(first)
    }
}
fn read_limited(mut reader:impl Read,cap:u64)->Result<Vec<u8>>{
    let mut bytes=Vec::new();
    reader.by_ref().take(cap+1).read_to_end(&mut bytes).map_err(|_|"Cannot read response")?;
    if bytes.len() as u64>cap{return Err("Response exceeds size limit".into());}Ok(bytes)
}
fn trusted_api(url:&Url,repo:&str)->bool{
    url.host_str()==Some("api.github.com")&&url.scheme()=="https"&&url.port_or_known_default()==Some(443)&&
    url.path().strip_prefix(format!("/repos/{repo}/releases/").as_str()).is_some_and(|p|p=="latest"||p.strip_prefix("assets/").is_some_and(|id|!id.is_empty()&&id.bytes().all(|b|b.is_ascii_digit())))
}
fn follow_redirect(auth:bool,original:&Url,next:&Url,repo:Option<&str>)->bool{
    auth&&original.origin()==next.origin()&&repo.is_some_and(|r|trusted_api(next,r))
}
struct Http{client:Client,repo:Option<String>,token:Option<HeaderValue>}
impl Http{
    fn new(repo:Option<String>)->Result<Self>{
        let token=if let Some(r)=&repo{token_for(r)?}else{None};
        let client=Client::builder().https_only(true).redirect(Policy::none()).referer(false).user_agent("Hoek-Updater/1").connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(600)).build().map_err(|_|"Cannot create HTTPS client")?;
        Ok(Self{client,repo,token})
    }
    fn get(&self,mut url:Url,accept:&str,cap:u64)->Result<Response>{
        let mut auth=self.repo.as_deref().is_some_and(|r|trusted_api(&url,r));
        for n in 0..=5{
            validate_url(&url)?;
            let mut request=self.client.get(url.clone()).header(ACCEPT,accept).header("Accept-Encoding","identity");
            if auth{
                if let Some(token)=&self.token{request=request.header(AUTHORIZATION,token.clone());}
                request=request.header("X-GitHub-Api-Version","2022-11-28");
            }
            let response=request.send().map_err(|_|"HTTPS download failed")?;
            if response.status().is_redirection(){
                if n==5{return Err("Too many redirects".into());}
                let loc=response.headers().get(LOCATION).ok_or("Missing redirect location")?.to_str().map_err(|_|"Invalid redirect")?;
                let next=url.join(loc).map_err(|_|"Invalid redirect address")?;
                validate_url(&next)?;auth=follow_redirect(auth,&url,&next,self.repo.as_deref());url=next;continue;
            }
            if response.status().as_u16()!=200{return Err(format!("Release request failed (HTTP {})",response.status().as_u16()));}
            if response.content_length().is_some_and(|n|n>cap){return Err("Content-Length exceeds size limit".into());}
            return Ok(response);
        }
        Err("Redirect limit reached".into())
    }
    fn api_url(repo:&str,rest:&str)->Result<Url>{https(&format!("https://api.github.com/repos/{repo}/releases/{rest}"))}
    fn load_release(&self,repo:&str)->Result<Release>{
        let data=read_limited(self.get(Self::api_url(repo,"latest")?,"application/vnd.github+json",2*1024*1024)?,2*1024*1024)?;
        let r:Release=serde_json::from_slice(&data).map_err(|_|"Malformed GitHub release response")?;
        if r.draft||r.prerelease{return Err("Only stable published releases are supported".into());}Ok(r)
    }
}
fn token_for(repo:&str)->Result<Option<HeaderValue>>{
    let token=match env::var(TOKEN_ENV){
        Ok(v)if !v.is_empty()=>Some(v),
        Ok(_)|Err(env::VarError::NotPresent)=>credential(repo),
        Err(_)=>return Err("Invalid GitHub token environment encoding".into()),
    };
    token.map(|v|{
        if v.len()>4096||v.bytes().any(|b|!b.is_ascii_graphic()){return Err("Invalid GitHub token encoding".into());}
        let mut value=HeaderValue::from_str(&format!("Bearer {v}")).map_err(|_|"Invalid GitHub token encoding")?;
        value.set_sensitive(true);Ok(value)
    }).transpose()
}
#[cfg(not(windows))]
fn credential(_: &str)->Option<String>{None}
#[cfg(windows)]
fn credential(repo:&str)->Option<String>{
    use windows_sys::Win32::Security::Credentials::{CredFree,CredReadW,CREDENTIALW,CRED_TYPE_GENERIC};
    let target:Vec<u16>=format!("Hoek/github/{repo}").encode_utf16().chain(Some(0)).collect();
    unsafe{
        let mut p:*mut CREDENTIALW=std::ptr::null_mut();
        if CredReadW(target.as_ptr(),CRED_TYPE_GENERIC,0,&mut p)==0||p.is_null(){return None;}
        let c=&*p;
        let token=if c.CredentialBlobSize==0||c.CredentialBlobSize>8192||c.CredentialBlob.is_null(){None}else{
            let blob=std::slice::from_raw_parts(c.CredentialBlob,c.CredentialBlobSize as usize);
            if blob.chunks_exact(2).all(|p|p[1]==0)&&blob.len()%2==0{String::from_utf16(&blob.chunks_exact(2).map(|p|u16::from_le_bytes([p[0],p[1]])).collect::<Vec<_>>()).ok()}
            else{String::from_utf8(blob.to_vec()).ok()}
        };
        CredFree(p.cast());token.map(|s|s.trim_end_matches('\0').to_owned())
    }
}
fn candidate(config:&Config)->Result<(Http,Manifest,Url)>{
    match &config.feed{
        Feed::Github(repo)=>{
            let http=Http::new(Some(repo.clone()))?;
            let release=http.load_release(repo)?;
            let download=|name:&str,cap:u64|->Result<Vec<u8>>{
                let a=release.asset(name)?;
                if a.size>cap{return Err("Release asset too large".into());}
                read_limited(http.get(Http::api_url(repo,&format!("assets/{}",a.id))?,"application/octet-stream",cap)?,cap)
            };
            let m=Manifest::verify(&download("hoek-update.manifest",MAX_MANIFEST)?,&download("hoek-update.sig",256)?,&config.key)?;
            if release.tag_name!=m.version.to_string()&&release.tag_name!=format!("v{}",m.version){return Err("Signed version does not match release tag".into());}
            if !m.asset.ends_with(".exe")||!m.asset.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-'|b'_')){return Err("Expected signed installer filename for GitHub feed".into());}
            let a=release.asset(&m.asset)?;
            if a.size!=m.size{return Err("Signed size differs from release size".into());}
            let url=Http::api_url(repo,&format!("assets/{}",a.id))?;
            Ok((http,m,url))
        }
        Feed::Public{manifest,signature}=>{
            let http=Http::new(None)?;
            let m=read_limited(http.get(manifest.clone(),"application/octet-stream",MAX_MANIFEST)?,MAX_MANIFEST)?;
            let s=read_limited(http.get(signature.clone(),"application/octet-stream",256)?,256)?;
            let m=Manifest::verify(&m,&s,&config.key)?;
            let url=https(&m.asset)?;Ok((http,m,url))
        }
    }
}
fn verify_installer(mut input:impl Read,mut output:impl Write,m:&Manifest)->Result<()>{
    let mut hash=Sha256::new();let mut total=0u64;let mut buffer=[0;64*1024];
    loop{
        let n=input.read(&mut buffer).map_err(|_|"Installer download interrupted")?;
        if n==0{break;}
        total+=n as u64;
        if total>m.size||total>MAX_INSTALLER{return Err("Installer exceeds signed byte count".into());}
        hash.update(&buffer[..n]);output.write_all(&buffer[..n]).map_err(|_|"Cannot write temporary installer")?;
    }
    if total!=m.size{return Err("Installer is truncated".into());}
    let actual:[u8;32]=hash.finalize().into();
    if actual!=m.digest{return Err("Installer SHA-256 verification failed".into());}
    output.flush().map_err(|_|"Cannot flush verified installer")?;Ok(())
}
#[cfg(windows)]
fn download_install(http:&Http,m:&Manifest,url:Url)->Result<()>{
    let temp=tempfile::Builder::new().prefix("hoek-update-").tempdir().map_err(|_|"Cannot create temporary update directory")?;
    use std::os::windows::fs::{OpenOptionsExt,MetadataExt};
    // Deny deletion/rename of staging directory through process creation; open
    // without following a reparse point, and reject reparse points outright.
    const OPEN_REPARSE_POINT:u32=0x00200000;
    const BACKUP_SEMANTICS:u32=0x02000000;
    const REPARSE_POINT:u32=0x400;
    const SHARE_READ:u32=1;
    const SHARE_WRITE:u32=2;
    let dir_guard=fs::OpenOptions::new().read(true).share_mode(SHARE_READ|SHARE_WRITE)
        .custom_flags(OPEN_REPARSE_POINT|BACKUP_SEMANTICS).open(temp.path())
        .map_err(|_|"Cannot lock temporary staging directory")?;
    let dm=dir_guard.metadata().map_err(|_|"Cannot inspect staging directory")?;
    if !dm.is_dir()||dm.file_attributes()&REPARSE_POINT!=0{return Err("Unsafe staging directory".into());}
    let path=temp.path().join("Hoek-Setup.exe");
    let file=fs::OpenOptions::new().create_new(true).write(true).share_mode(0).open(&path).map_err(|_|"Cannot stage installer")?;
    verify_installer(http.get(url,"application/octet-stream",m.size)?,&file,m)?;
    file.sync_all().map_err(|_|"Cannot sync installer")?;
    drop(file);
    // Reopen read-only, denying concurrent write/delete handles. Rehash that
    // exact locked file (including size) to cover the transition above.
    let locked=fs::OpenOptions::new().read(true).share_mode(SHARE_READ).custom_flags(OPEN_REPARSE_POINT)
        .open(&path).map_err(|_|"Cannot lock verified installer")?;
    let fm=locked.metadata().map_err(|_|"Cannot inspect verified installer")?;
    if !fm.is_file()||fm.file_attributes()&REPARSE_POINT!=0{return Err("Unsafe staged installer".into());}
    verify_installer(&locked,io::sink(),m)?;
    std::process::Command::new(&path).current_dir(temp.path()).env_remove(TOKEN_ENV).spawn().map_err(|_|"Cannot start verified installer")?;
    drop(locked);
    drop(dir_guard);
    let _kept_dir=temp.keep();
    println!("Verified installer started. Follow its setup prompts.");Ok(())
}
#[cfg(not(windows))]
fn download_install(_: &Http,_:&Manifest,_:Url)->Result<()>{Err("Installation requires Windows".into())}
fn default_config()->Option<PathBuf>{env::var_os("LOCALAPPDATA").map(PathBuf::from).map(|p|p.join("Hoek").join("update.conf"))}
enum ConfigError{ Missing, Invalid(String) }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum TrustStatus{ Configured,NotConfigured,Invalid }
impl TrustStatus{
    fn token(self)->&'static str{match self{Self::Configured=>"configured",Self::NotConfigured=>"not-configured",Self::Invalid=>"invalid-config"}}
    fn code(self)->i32{match self{Self::Configured=>0,Self::NotConfigured=>2,Self::Invalid=>3}}
}
fn config_io_error(error:io::Error)->ConfigError{
    if error.kind()==io::ErrorKind::NotFound{ConfigError::Missing}
    else{ConfigError::Invalid("Cannot read trusted local update configuration".into())}
}
/// Trust configuration is a local file, not a URL, mounted remote drive,
/// device, or reparse path. This preflight also makes trust-status an offline
/// operation on Windows, even if --config is explicitly supplied.
#[cfg(windows)]
fn checked_config_path(path:&Path)->std::result::Result<PathBuf,ConfigError>{
    use std::{os::windows::fs::MetadataExt,path::{Component,Prefix}};
    #[link(name="kernel32")]
    extern "system" {fn GetDriveTypeW(root:*const u16)->u32;}
    let path=std::path::absolute(path).map_err(config_io_error)?;
    let mut parts=path.components();
    let letter=match parts.next(){
        Some(Component::Prefix(p))=>match p.kind(){Prefix::Disk(c)|Prefix::VerbatimDisk(c)=>c,_=>return Err(ConfigError::Invalid("Update configuration must be on a local fixed drive".into()))},
        _=>return Err(ConfigError::Invalid("Update configuration must be on a local fixed drive".into())),
    };
    if parts.next()!=Some(Component::RootDir) || parts.any(|p|matches!(p,Component::ParentDir)) || unsafe{GetDriveTypeW([letter as u16,58,92,0].as_ptr())}!=3{
        return Err(ConfigError::Invalid("Update configuration must be on a local fixed drive".into()));
    }
    let parents=path.ancestors().collect::<Vec<_>>();
    for step in parents.into_iter().rev(){
        let meta=fs::symlink_metadata(step).map_err(config_io_error)?;
        if meta.file_attributes()&0x400!=0 || (step==path && !meta.is_file()) {
            return Err(ConfigError::Invalid("Update configuration must be an ordinary local file".into()));
        }
    }
    Ok(path)
}
#[cfg(not(windows))]
fn checked_config_path(path:&Path)->std::result::Result<PathBuf,ConfigError>{Ok(path.to_owned())}
fn read_config(path:&Path)->std::result::Result<Config,ConfigError>{
    let path=checked_config_path(path)?;
    let f=fs::File::open(path).map_err(config_io_error)?;
    if !f.metadata().map_err(config_io_error)?.is_file(){return Err(ConfigError::Invalid("Update configuration is not an ordinary file".into()));}
    let data=read_limited(f,MAX_MANIFEST).map_err(ConfigError::Invalid)?;
    let text=std::str::from_utf8(&data).map_err(|_|ConfigError::Invalid("Invalid config encoding".into()))?;
    Config::parse(text).map_err(ConfigError::Invalid)
}
fn load_config(path:&Path)->Result<Config>{
    read_config(path).map_err(|e|match e{
        ConfigError::Missing=>"No trusted update configuration; updater disabled".into(),
        ConfigError::Invalid(message)=>message,
    })
}
/// Read/parse only. Do not initialize Http, resolve a credential, fetch a
/// release, or infer that any actual update is available.
fn trust_status(path:Option<&Path>)->TrustStatus{
    match path.map(read_config){
        None|Some(Err(ConfigError::Missing))=>TrustStatus::NotConfigured,
        Some(Ok(_))=>TrustStatus::Configured,
        Some(Err(ConfigError::Invalid(_)))=>TrustStatus::Invalid,
    }
}
fn run()->Result<(i32,bool)>{
    let(mut config,mut mode,mut yes)=(default_config(),None,false);
    let mut args=env::args_os().skip(1);
    while let Some(arg)=args.next(){
        match arg.to_str(){
            Some("--config")=>config=Some(PathBuf::from(args.next().ok_or("Missing config path")?)),
            Some("--yes")if !yes=>yes=true,
            Some("check")|Some("install")|Some("trust-status")if mode.is_none()=>mode=arg.into_string().ok(),
            Some("--help")|Some("-h")=>{println!("hoek-update [--config FILE] trust-status | check | install [--yes]");return Ok((0,false));}
            _=>return Err("Usage: hoek-update [--config FILE] trust-status | check | install [--yes]".into())
        }
    }
    if yes&&mode.as_deref()!=Some("install"){return Err("--yes requires explicit install command".into());}
    let mode=mode.as_deref().unwrap_or("install");
    if mode=="trust-status"{
        let status=trust_status(config.as_deref());
        println!("{}",status.token());
        return Ok((status.code(),false));
    }
    let config=load_config(&config.ok_or("Missing LOCALAPPDATA; provide a trusted config path")?)?;
    let current=Version::parse(env!("CARGO_PKG_VERSION"))?;
    let(http,m,url)=candidate(&config)?;
    if !m.newer_than(current)?{println!("Hoek {current} is up to date (signed release).");return Ok((0,false));}
    println!("Signed Hoek update {current} -> {} ({} bytes).",m.version,m.size);
    if mode=="check"{return Ok((0,false));}
    if !yes{
        print!("Install this signed release? [y/N] ");io::stdout().flush().map_err(|_|"Cannot prompt")?;
        let mut answer=String::new();io::stdin().read_line(&mut answer).map_err(|_|"Cannot read confirmation")?;
        if !matches!(answer.trim(),"y"|"Y"|"yes"|"YES"){println!("Cancelled.");return Ok((0,false));}
    }
    download_install(&http,&m,url).map(|_|(0,true))
}
fn main(){
    let interactive=env::args_os().len()==1;
    let(exit,started)=match run(){Ok(result)=>result,Err(e)=>{eprintln!("Hoek update: {e}");(1,false)}};
    if interactive&&!started{
        use std::io::IsTerminal;
        if io::stdin().is_terminal(){println!("Press Enter to close.");let _=io::stdin().read_line(&mut String::new());}
    }
    std::process::exit(exit);
}
#[cfg(test)]
mod tests{
    use super::*;
    use ed25519_dalek::{SigningKey,Signer};
    const BODY:&[u8]=b"abc";
    fn string_hex(bytes:&[u8])->String{bytes.iter().map(|b|format!("{b:02x}")).collect()}
    fn key()->SigningKey{SigningKey::from_bytes(&[7;32])}
    fn manifest_text(size:u64)->String{
        format!("schema=1\nversion=0.1.10\nasset_url=Hoek-Setup.exe\nsize={size}\nsha256={}\n",string_hex(&Sha256::digest(BODY)))
    }
    fn signed_m(m:&str)->Result<Manifest>{
        let sk=key();let sig=string_hex(&sk.sign(m.as_bytes()).to_bytes());
        Manifest::verify(m.as_bytes(),sig.as_bytes(),&sk.verifying_key())
    }
    #[test]fn verifies_and_rejects_modified_metadata_or_wrong_key(){
        let sk=key();let m=manifest_text(3);let sig=string_hex(&sk.sign(m.as_bytes()).to_bytes());
        assert!(Manifest::verify(m.as_bytes(),sig.as_bytes(),&sk.verifying_key()).is_ok());
        let modified=m.replace("0.1.10","0.1.11");
        assert!(Manifest::verify(modified.as_bytes(),sig.as_bytes(),&sk.verifying_key()).is_err());
        assert!(Manifest::verify(m.as_bytes(),sig.as_bytes(),&SigningKey::from_bytes(&[8;32]).verifying_key()).is_err());
        assert!(Manifest::verify(m.as_bytes(),b"",&sk.verifying_key()).is_err());
    }
    #[test]fn verified_manifest_still_must_be_valid(){
        assert!(signed_m(&manifest_text(MAX_INSTALLER+1)).is_err());
        assert!(signed_m(&manifest_text(0)).is_err());
        assert!(signed_m(&manifest_text(3).replace("schema=1","schema=2")).is_err());
        assert!(signed_m(&manifest_text(3).replace("version=0.1.10","version=0.1.10-beta")).is_err());
        assert!(signed_m(&manifest_text(3).replace("sha256=","sha256=x")).is_err());
    }
    #[test]fn rejects_downgrades_and_uses_numeric_components(){
        let m=signed_m(&manifest_text(3)).unwrap();
        assert_eq!(m.newer_than(Version::parse("0.1.9").unwrap()),Ok(true));
        assert_eq!(m.newer_than(Version::parse("0.1.10").unwrap()),Ok(false));
        assert!(m.newer_than(Version::parse("0.2.0").unwrap()).is_err());
        assert!(Version::parse("0.01.10").is_err());
    }
    #[test]fn installer_hash_and_exact_byte_count(){
        let m=signed_m(&manifest_text(3)).unwrap();
        let mut output=Vec::new();assert!(verify_installer(BODY,&mut output,&m).is_ok());assert_eq!(output,BODY);
        for b in [&b"ab"[..],&b"abcd"[..],&b"abd"[..]]{assert!(verify_installer(b,io::sink(),&m).is_err());}
    }
    #[test]fn config_modes_and_auth_scope(){
        let public=string_hex(&key().verifying_key().to_bytes());
        assert!(Config::parse(&format!("github_repo=Skiftare/hoek-wm\npublic_key_hex={public}")).is_ok());
        assert!(Config::parse(&format!("github_repo=../hoek-wm\npublic_key_hex={public}")).is_err());
        assert!(Config::parse(&format!("github_repo=Skiftare/hoek-wm\nmanifest_url=https://a.com\npublic_key_hex={public}")).is_err());
        assert!(Config::parse("github_repo=Skiftare/hoek-wm").is_err());
        assert!(Config::parse(&format!("manifest_url=https://a.com/m\nsignature_url=https://a.com/s\npublic_key_hex={public}")).is_ok());
        for u in ["http://a.com","https://user:pass@a.com","https://a.com#fragment","https://a.com:8080"]{assert!(https(u).is_err());}
        let repo="Skiftare/hoek-wm";
        let api=Http::api_url(repo,"assets/12").unwrap();
        let cdn=https("https://cdn.example/asset?signature=secret").unwrap();
        let other=Http::api_url("Other/project","assets/12").unwrap();
        assert!(trusted_api(&api,repo));assert!(!trusted_api(&other,repo));
        assert!(!follow_redirect(true,&api,&cdn,Some(repo)));
        assert!(!follow_redirect(true,&api,&other,Some(repo)));
        assert!(!follow_redirect(false,&cdn,&api,Some(repo)));
        assert!(follow_redirect(true,&api,&Http::api_url(repo,"assets/13").unwrap(),Some(repo)));
    }
    #[test]fn trust_status_is_offline_and_reports_invalid_or_missing_config(){
        let dir=env::temp_dir().join(format!("hoek-trust-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
        let _cleanup=Cleanup(dir.clone());
        let path=dir.join("update.conf");
        assert_eq!(trust_status(None),TrustStatus::NotConfigured);
        assert_eq!(trust_status(Some(&path)),TrustStatus::NotConfigured);
        assert_eq!(trust_status(Some(&dir)),TrustStatus::Invalid);
        fs::write(&path,"github_repo=Skiftare/hoek-wm\n").unwrap();
        assert_eq!(trust_status(Some(&path)),TrustStatus::Invalid);
        let public=string_hex(&key().verifying_key().to_bytes());
        // .invalid is deliberately unreachable. Valid local config is enough;
        // status must not resolve or contact it.
        fs::write(&path,format!("manifest_url=https://unreachable.invalid/m\nsignature_url=https://unreachable.invalid/s\npublic_key_hex={public}\n")).unwrap();
        assert_eq!(trust_status(Some(&path)),TrustStatus::Configured);
        fs::write(&path,format!("github_repo=Skiftare/hoek-wm\npublic_key_hex={}\n", "00".repeat(32))).unwrap();
        assert_eq!(trust_status(Some(&path)),TrustStatus::Invalid);
        fs::write(&path,vec![b'a';MAX_MANIFEST as usize+1]).unwrap();
        assert_eq!(trust_status(Some(&path)),TrustStatus::Invalid);
        assert_eq!((TrustStatus::Configured.token(),TrustStatus::Configured.code()),("configured",0));
        assert_eq!((TrustStatus::NotConfigured.token(),TrustStatus::NotConfigured.code()),("not-configured",2));
        assert_eq!((TrustStatus::Invalid.token(),TrustStatus::Invalid.code()),("invalid-config",3));
    }
    #[test]fn response_cap_and_duplicate_release_asset(){
        assert_eq!(read_limited(BODY,3).unwrap(),BODY);assert!(read_limited(BODY,2).is_err());
        let r=Release{draft:false,prerelease:false,tag_name:"v1.0.0".into(),assets:vec![Asset{name:"a".into(),id:1,size:2},Asset{name:"a".into(),id:2,size:3}]};
        assert!(r.asset("a").is_err());assert!(r.asset("b").is_err());
    }
}
