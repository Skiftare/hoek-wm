//! Pure bounded v1 maintenance record codec (same format as reviewed prototype).
//! This module does not perform I/O. Production preflight only decodes;
//! transition/encode coverage remains synthetic tests for future integration.
//! CRC detects accidental corruption, not same-user adversarial tampering.

use crate::maintenance_policy::{
    Block, Consent, CoordinatorProof, Evidence, Gate, Id, InstallKey, InstallProof,
    JournalProof, Lease, MsiStep, Outcome, Phase, Plan, ProcessIdentity, Release,
    RuntimeProof, TransactionProof, Version,
};

const MAGIC: [u8; 8] = *b"HKMNT001";
pub(crate) const MAX_RECORD: usize = 256;
pub(crate) const LOCK_NAME: &str = "maintenance-v1.lock";
pub(crate) const RECORD_NAME: &str = "maintenance-v1.bin";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Policy(Block),
    Corrupt,
    IdentityMismatch,
    GenerationExhausted,
    Missing,
    IncompleteInitialization,
    InitializationUnverified,
    UnsafeProfile,
    UnsafeFile,
    UserContextUnverified,
    Busy,
    Io(&'static str, Option<i32>),
    Changed,
    Poisoned,
}
impl From<Block> for Error {
    fn from(value: Block) -> Self { Error::Policy(value) }
}
pub(crate) type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Record {
    pub key: InstallKey,
    pub generation: u64,
    pub gate: Gate,
}

/// Every mutating public operation applies the existing reviewed pure policy;
/// callers cannot serialize an arbitrary replacement gate via Journal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    ReserveRuntime { release: Release, lease: Lease },
    RetireRuntime,
    CompleteRecovery { approved: Consent },
    BeginMaintenance { plan: Plan, lease: Lease, approved: Consent },
    Prepare,
    BeginTransaction,
    Finish { outcome: Outcome },
    RecoverAbandoned { outcome: Outcome, approved: Consent },
}

fn key_valid(k: InstallKey) -> bool {
    k.user.0 != [0;16] && k.directory != [0;32] && k.family.0 != [0;16]
}
fn gate_key(gate: Gate) -> Option<InstallKey> {
    match gate {
        Gate::Runtime{key,..}|Gate::RecoveryPending{key,..}=>Some(key),
        Gate::Maintenance{plan,..}=>Some(plan.key),
        _=>None,
    }
}
impl Record {
    fn validate(self) -> Result<()> {
        if self.generation == 0 || !key_valid(self.key) { return Err(Error::Corrupt); }
        self.gate.validate().map_err(|_|Error::Corrupt)?;
        if gate_key(self.gate).is_some_and(|k|k!=self.key) {
            return Err(Error::IdentityMismatch);
        }
        Ok(())
    }
    fn initial(key: InstallKey, ev: Evidence) -> Result<Self> {
        // Creation is explicit, never the default after a failed read.
        // All existing Hoek recovery families must have been checked.
        if !key_valid(key) || ev.key!=key { return Err(Error::IdentityMismatch); }
        if ev.journals!=JournalProof::Clear || ev.transaction!=TransactionProof::Clear {
            return Err(Error::InitializationUnverified);
        }
        let starter = match ev.runtime {
            RuntimeProof::Clear=>true,
            RuntimeProof::StarterOnly(lease)=> {
                lease.id.0 != [0;16] && lease.owner.pid!=0 && lease.owner.session!=0 &&
                lease.owner.creation_100ns!=0 && ev.coordinator==CoordinatorProof::Live(lease)
            },
            _=>false,
        };
        let install = match ev.installed {
            InstallProof::Absent=>ev.runtime==RuntimeProof::Clear,
            InstallProof::Exact(release)=>Plan{key,old:None,new:Some(release)}.operation().is_ok(),
            _=>false,
        };
        if !starter || !install { return Err(Error::InitializationUnverified); }
        Ok(Self{key,generation:1,gate:Gate::Idle})
    }
    fn next(self, change: Change, ev: Evidence) -> Result<Self> {
        self.validate()?;
        if ev.key!=self.key { return Err(Error::IdentityMismatch); }
        let gate=match change {
            Change::ReserveRuntime{release,lease}=>self.gate.reserve_runtime(self.key,release,lease,ev)?,
            Change::RetireRuntime=>self.gate.retire_runtime(ev)?,
            Change::CompleteRecovery{approved}=>self.gate.complete_recovery(approved,ev)?,
            Change::BeginMaintenance{plan,lease,approved}=>{
                if plan.key!=self.key{return Err(Error::IdentityMismatch);}
                self.gate.begin_maintenance(plan,lease,approved,ev)?
            },
            Change::Prepare=>self.gate.prepare(ev)?,
            Change::BeginTransaction=>self.gate.begin_transaction(ev)?,
            Change::Finish{outcome}=>self.gate.finish(outcome,ev)?,
            Change::RecoverAbandoned{outcome,approved}=>self.gate.recover_abandoned(outcome,approved,ev)?,
        };
        let next=Self{key:self.key,generation:self.generation.checked_add(1)
            .ok_or(Error::GenerationExhausted)?,gate};
        next.validate()?;
        Ok(next)
    }
}

/// Strict little-endian v1 format: fixed magic, generation, bound install key,
/// exact tagged record, CRC32. Unknown fields/versions/trailing bytes fail
/// closed, and no decode error becomes Idle. No strings or paths to interpret.
fn crc32(bytes:&[u8])->u32 {
    let mut crc=!0u32;
    for &byte in bytes {
        crc^=u32::from(byte);
        for _ in 0..8 {
            crc=(crc>>1)^(0xedb88320u32 & (0u32.wrapping_sub(crc&1)));
        }
    }
    !crc
}
fn put_release(b:&mut Vec<u8>,r:Release) {
    b.extend_from_slice(&r.product.0);
    b.push(r.version.major);b.push(r.version.minor);
    b.extend_from_slice(&r.version.build.to_le_bytes());
    b.extend_from_slice(&r.payload_sha256);
}
fn put_opt_release(b:&mut Vec<u8>,r:Option<Release>) {
    match r{None=>b.push(0),Some(r)=>{b.push(1);put_release(b,r);}}
}
fn put_lease(b:&mut Vec<u8>,l:Lease) {
    b.extend_from_slice(&l.id.0);
    b.extend_from_slice(&l.owner.pid.to_le_bytes());
    b.extend_from_slice(&l.owner.session.to_le_bytes());
    b.extend_from_slice(&l.owner.creation_100ns.to_le_bytes());
}
fn encode(record: Record) -> Result<Vec<u8>> {
    record.validate()?;
    let mut bytes=Vec::with_capacity(MAX_RECORD);
    bytes.extend_from_slice(&MAGIC);
    bytes.extend_from_slice(&record.generation.to_le_bytes());
    bytes.extend_from_slice(&record.key.user.0);
    bytes.extend_from_slice(&record.key.directory);
    bytes.extend_from_slice(&record.key.family.0);
    match record.gate {
        Gate::Idle=>bytes.push(0),
        Gate::Runtime{release,lease,..}=>{bytes.push(1);put_release(&mut bytes,release);put_lease(&mut bytes,lease);}
        Gate::RecoveryPending{release,..}=>{bytes.push(2);put_release(&mut bytes,release);}
        Gate::Maintenance{plan,lease,phase}=>{
            bytes.push(3);
            bytes.push(match phase {Phase::Preparing=>1,Phase::Prepared=>2,Phase::Executing=>3});
            put_opt_release(&mut bytes,plan.old);put_opt_release(&mut bytes,plan.new);
            put_lease(&mut bytes,lease);
        }
        Gate::Invalid=>return Err(Error::Corrupt),
    }
    let crc=crc32(&bytes);
    bytes.extend_from_slice(&crc.to_le_bytes());
    if bytes.len()>MAX_RECORD { return Err(Error::Corrupt); }
    Ok(bytes)
}
struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take<const N:usize>(&mut self)->Result<[u8;N]> {
        if self.0.len()<N{return Err(Error::Corrupt);}
        let (part,rest)=self.0.split_at(N);self.0=rest;
        part.try_into().map_err(|_|Error::Corrupt)
    }
    fn byte(&mut self)->Result<u8>{Ok(self.take::<1>()?[0])}
    fn u16(&mut self)->Result<u16>{Ok(u16::from_le_bytes(self.take()?))}
    fn u32(&mut self)->Result<u32>{Ok(u32::from_le_bytes(self.take()?))}
    fn u64(&mut self)->Result<u64>{Ok(u64::from_le_bytes(self.take()?))}
    fn id(&mut self)->Result<Id>{Ok(Id(self.take()?))}
    fn release(&mut self)->Result<Release>{
        Ok(Release{product:self.id()?,version:Version{major:self.byte()?,minor:self.byte()?,build:self.u16()?},payload_sha256:self.take()?})
    }
    fn opt_release(&mut self)->Result<Option<Release>>{
        match self.byte()?{0=>Ok(None),1=>Ok(Some(self.release()?)),_=>Err(Error::Corrupt)}
    }
    fn lease(&mut self)->Result<Lease>{
        Ok(Lease{id:self.id()?,owner:ProcessIdentity{pid:self.u32()?,session:self.u32()?,creation_100ns:self.u64()?}})
    }
}
fn decode(bytes:&[u8],expected:InstallKey)->Result<Record>{
    if bytes.len()<4 || bytes.len()>MAX_RECORD || !key_valid(expected) {return Err(Error::Corrupt);}
    let (body,checksum)=bytes.split_at(bytes.len()-4);
    if checksum!=crc32(body).to_le_bytes(){return Err(Error::Corrupt);}
    let mut r=Reader(body);
    if r.take::<8>()?!=MAGIC{return Err(Error::Corrupt);}
    let generation=r.u64()?;
    let key=InstallKey{user:r.id()?,directory:r.take()?,family:r.id()?};
    if key!=expected{return Err(Error::IdentityMismatch);}
    let gate=match r.byte()? {
        0=>Gate::Idle,
        1=>Gate::Runtime{key,release:r.release()?,lease:r.lease()?},
        2=>Gate::RecoveryPending{key,release:r.release()?},
        3=>{
            let phase=match r.byte()?{1=>Phase::Preparing,2=>Phase::Prepared,3=>Phase::Executing,_=>return Err(Error::Corrupt)};
            let plan=Plan{key,old:r.opt_release()?,new:r.opt_release()?};
            Gate::Maintenance{plan,lease:r.lease()?,phase}
        },
        _=>return Err(Error::Corrupt),
    };
    if !r.0.is_empty(){return Err(Error::Corrupt);}
    let record=Record{key,generation,gate};record.validate()?;Ok(record)
}

/// Decode for status only, using the key held in the existing record. This
/// is NOT proof that the stored directory/family is the actual installation.
/// Validate complete encoding and actual user scope; callers must never
/// authorize activation from this observation alone.
pub(crate) fn decode_for_status(bytes:&[u8],actual_user:Id)->Result<Record>{
    if bytes.len()<4 || bytes.len()>MAX_RECORD {return Err(Error::Corrupt);}
    let (body,checksum)=bytes.split_at(bytes.len()-4);
    if checksum!=crc32(body).to_le_bytes(){return Err(Error::Corrupt);}
    let mut r=Reader(body);
    if r.take::<8>()?!=MAGIC{return Err(Error::Corrupt);}
    let _generation=r.u64()?;
    let key=InstallKey{user:r.id()?,directory:r.take()?,family:r.id()?};
    let decoded=decode(bytes,key)?;
    if decoded.key.user!=actual_user{return Err(Error::IdentityMismatch);}
    Ok(decoded)
}

/// Pure commit contract shared by native persistence and tests. A competing or
/// stale file must not be overwritten merely because a transition was legal
/// in memory. Compare exact prior record, including generation.
fn check_prior(actual:Option<Record>,prior:Option<Record>)->Result<()> {
    if actual==prior{Ok(())}else{Err(Error::Changed)}
}


#[cfg(test)]
mod tests{
    use super::*;
    use crate::maintenance_policy::{PreservationProof,RuntimeProof};
    pub(super) fn key()->InstallKey{InstallKey{user:Id([1;16]),directory:[2;32],family:Id([3;16])}}
    pub(super) fn release(n:u8)->Release{
        Release{product:Id([n+10;16]),version:Version{major:0,minor:3,build:n.into()},payload_sha256:[n;32]}
    }
    pub(super) fn lease(n:u8)->Lease{
        Lease{id:Id([n;16]),owner:ProcessIdentity{pid:n.into(),session:1,creation_100ns:n.into()}}
    }
    pub(super) fn plan()->Plan{Plan{key:key(),old:Some(release(1)),new:Some(release(2))}}
    pub(super) fn evidence()->Evidence{
        Evidence{key:key(),runtime:RuntimeProof::Clear,journals:JournalProof::Clear,
            transaction:TransactionProof::Clear,installed:InstallProof::Exact(release(1)),
            coordinator:CoordinatorProof::Live(lease(9)),preservation:PreservationProof::Verified}
    }
    fn idle()->Record{Record::initial(key(),evidence()).unwrap()}
    fn prepared()->Record{
        idle().next(Change::BeginMaintenance{plan:plan(),lease:lease(9),approved:Consent::Explicit},evidence())
            .unwrap().next(Change::Prepare,evidence()).unwrap()
    }
    #[test] fn crc_known_vector(){assert_eq!(crc32(b"123456789"),0xcbf43926);}
    #[test] fn roundtrip_all_record_states(){
        let records=[
            idle(),
            Record{key:key(),generation:2,gate:Gate::Runtime{key:key(),release:release(1),lease:lease(9)}},
            Record{key:key(),generation:3,gate:Gate::RecoveryPending{key:key(),release:release(1)}},
            prepared(),prepared().next(Change::BeginTransaction,evidence()).unwrap(),
        ];
        for r in records{let bytes=encode(r).unwrap();assert_eq!(decode(&bytes,key()),Ok(r));}
    }
    #[test] fn corruption_and_truncation_are_not_idle(){
        let bytes=encode(prepared()).unwrap();
        for n in 0..bytes.len(){
            let mut copy=bytes.clone();copy[n]^=1;
            assert_eq!(decode(&copy,key()),Err(Error::Corrupt));
            assert_eq!(decode(&bytes[..n],key()),Err(Error::Corrupt));
        }
        let mut trailing=bytes;trailing.push(0);assert_eq!(decode(&trailing,key()),Err(Error::Corrupt));
    }
    #[test] fn checksum_valid_unknown_tag_rejected(){
        let mut bytes=encode(idle()).unwrap();
        let n=bytes.len();bytes[n-5]=255;let crc=crc32(&bytes[..n-4]);bytes[n-4..].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(decode(&bytes,key()),Err(Error::Corrupt));
    }
    #[test] fn status_decoder_does_not_authorize_foreign_scope(){
        let bytes=encode(idle()).unwrap();
        assert_eq!(decode_for_status(&bytes,key().user),Ok(idle()));
        assert_eq!(decode_for_status(&bytes,Id([7;16])),Err(Error::IdentityMismatch));
        let mut bad=bytes;bad[12]^=1;
        assert_eq!(decode_for_status(&bad,key().user),Err(Error::Corrupt));
    }
    #[test] fn exact_identity_and_generation_required(){
        assert_eq!(decode(&encode(idle()).unwrap(),InstallKey{directory:[4;32],..key()}),Err(Error::IdentityMismatch));
        assert_eq!(encode(Record{generation:0,..idle()}),Err(Error::Corrupt));
        let bad=Record{gate:Gate::Runtime{key:InstallKey{family:Id([4;16]),..key()},release:release(1),lease:lease(9)},..idle()};
        assert_eq!(encode(bad),Err(Error::IdentityMismatch));
        let exhausted=Record{generation:u64::MAX,..idle()};
        assert_eq!(exhausted.next(Change::BeginMaintenance{plan:plan(),lease:lease(9),approved:Consent::Explicit},evidence()),
            Err(Error::GenerationExhausted));
    }
    #[test] fn no_initialization_on_unknown_runtime_journal_or_transaction(){
        for ev in [
            Evidence{runtime:RuntimeProof::SameInstallPresent,..evidence()},
            Evidence{journals:JournalProof::Pending,..evidence()},
            Evidence{transaction:TransactionProof::Unverified,..evidence()},
            Evidence{installed:InstallProof::Unverified,..evidence()},
            Evidence{runtime:RuntimeProof::StarterOnly(lease(8)),..evidence()},
        ]{assert_eq!(Record::initial(key(),ev),Err(Error::InitializationUnverified));}
        assert!(Record::initial(key(),Evidence{runtime:RuntimeProof::StarterOnly(lease(9)),..evidence()}).is_ok());
    }
    #[test] fn no_clobber_compare_prior_and_stale_generation(){
        let prior=idle();let next=prepared();
        assert_eq!(check_prior(Some(prior),None),Err(Error::Changed));
        assert_eq!(check_prior(Some(next),Some(prior)),Err(Error::Changed));
        assert_eq!(check_prior(None,Some(prior)),Err(Error::Changed));
        assert_eq!(check_prior(Some(prior),Some(prior)),Ok(()));
    }
    #[test] fn retained_marker_blocks_start_until_explicit_verified_recovery(){
        let executing=prepared().next(Change::BeginTransaction,evidence()).unwrap();
        let restored=decode(&encode(executing).unwrap(),key()).unwrap();
        assert_eq!(restored.next(Change::ReserveRuntime{release:release(1),lease:lease(9)},evidence()),
            Err(Error::Policy(Block::MaintenanceHeld)));
        let gone=Evidence{coordinator:CoordinatorProof::Exited(lease(9)),..evidence()};
        assert_eq!(restored.next(Change::RecoverAbandoned{outcome:Outcome::RolledBack,approved:Consent::Missing},gone),
            Err(Error::Policy(Block::ApprovalRequired)));
        let result=restored.next(Change::RecoverAbandoned{outcome:Outcome::RolledBack,approved:Consent::Explicit},gone).unwrap();
        assert_eq!(result.gate,Gate::Idle);
        assert_eq!(result.generation,restored.generation+1);
    }
}
