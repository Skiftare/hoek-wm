"""Sign the exact update manifest bytes with an externally provisioned Ed25519 key."""
import base64, hashlib, os, re, subprocess, tempfile
from pathlib import Path
out=Path('dist'); version=os.environ['HOEK_VERSION']; secret=os.environ.pop('HOEK_UPDATE_SIGNING_KEY_B64',''); pin=os.environ.get('HOEK_UPDATE_PUBLIC_KEY_HEX','')
if not re.fullmatch(r'(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)',version): raise SystemExit('Bad version')
if not pin and not secret: print('Signing not provisioned: manual downloads only'); raise SystemExit(0)
if not secret or not re.fullmatch('[0-9a-f]{64}',pin): raise SystemExit('Incomplete signing configuration')
exe=out/'Hoek-Setup.exe'
with tempfile.TemporaryDirectory() as t:
    temp=Path(t); key=temp/'key'; fd=os.open(key,os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600)
    with os.fdopen(fd,'wb') as f: f.write(base64.b64decode(secret,validate=True))
    der=subprocess.check_output(['openssl','pkey','-in',str(key),'-pubout','-outform','DER'])
    if der!=bytes.fromhex('302a300506032b6570032100'+pin): raise SystemExit('Pin and Ed25519 key differ')
    manifest=f'schema=1\nversion={version}\nasset_url={exe.name}\nsize={exe.stat().st_size}\nsha256={hashlib.sha256(exe.read_bytes()).hexdigest()}\n'.encode('ascii')
    m=temp/'manifest'; m.write_bytes(manifest)
    sig=subprocess.check_output(['openssl','pkeyutl','-sign','-inkey',str(key),'-rawin','-in',str(m)])
    if len(sig)!=64: raise SystemExit('Signature size unexpected')
    (temp/'sig').write_bytes(sig); (temp/'pub.der').write_bytes(der)
    subprocess.run(['openssl','pkeyutl','-verify','-rawin','-pubin','-keyform','DER','-inkey',str(temp/'pub.der'),'-in',str(m),'-sigfile',str(temp/'sig')],check=True)
    (out/'hoek-update.manifest').write_bytes(manifest); (out/'hoek-update.sig').write_bytes((sig.hex()+'\n').encode('ascii'))
