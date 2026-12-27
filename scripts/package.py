"""Build the portable ZIP and per-user NSIS installer from native Windows executables."""
import argparse, hashlib, os, re, shutil, struct, subprocess, tempfile, zipfile
from pathlib import Path
ROOT = Path(__file__).resolve().parents[1]
APPS = ('hoek-wm','hoek-session','hoek-panel','hoek-launcher','hoek-update')
def main():
    # Deliberately unconditional on all 0.3.0 source-only paths (including --zip-only).
    raise SystemExit("Hoek 0.3.0 source-only: setup, portable packaging and servicing are blocked until the maintenance coordinator and rollback are validated.")
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bin-dir', required=True, type=Path)
    parser.add_argument('--dist', type=Path, default=ROOT/'dist')
    parser.add_argument('--makensis')
    parser.add_argument('--zip-only',action='store_true')
    args=parser.parse_args()
    version=re.search(r'(?m)^version = "(\d+\.\d+\.\d+)"$',(ROOT/'Cargo.toml').read_text()).group(1)
    dist=args.dist.resolve(); dist.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='hoek-package-') as name:
        stage=Path(name)
        for app in APPS:
            exe=args.bin_dir/(app+'.exe'); data=exe.read_bytes()
            if data[:2]!=b'MZ' or len(data)<64: raise ValueError(f'{exe} is not PE')
            pe=struct.unpack_from('<I',data,60)[0]
            if data[pe:pe+6]!=b'PE\0\0d\x86': raise ValueError(f'{exe} is not x86-64 PE')
            shutil.copyfile(exe,stage/exe.name)
        (stage/'docs').mkdir()
        (stage/'wallpapers').mkdir()
        for name in ('graphite.jpg','amber.jpg','monolith.jpg'):
            shutil.copyfile(ROOT/'wallpapers'/name,stage/'wallpapers'/name)
        for rel in ['ARCHITECTURE.md','docs/VALIDATION.md','docs/RELEASES.md','docs/COMPATIBILITY.md','docs/NATIVE_DESKTOPS.md','docs/DEPENDENCIES.md']:
            shutil.copyfile(ROOT/rel,stage/rel)
        readme=(ROOT/'README.md').read_text(encoding='utf-8')
        (stage/'README.md').write_text(readme.replace('(crates/hoek-config/config.example.toml)','(hoek.example.toml)'),encoding='utf-8')
        shutil.copyfile(ROOT/'crates/hoek-config/config.example.toml',stage/'hoek.example.toml')
        key=os.environ.get('HOEK_UPDATE_PUBLIC_KEY_HEX',''); repo=os.environ.get('GITHUB_REPOSITORY','Skiftare/hoek-wm')
        if key:
            if not re.fullmatch('[0-9a-f]{64}',key) or not re.fullmatch('[a-zA-Z0-9-]+/[A-Za-z0-9_.-]+',repo): raise ValueError('Invalid trust config')
            (stage/'update.example.conf').write_bytes(f'github_repo={repo}\npublic_key_hex={key}\n'.encode('ascii'))
        with zipfile.ZipFile(dist/'hoek-windows-x64.zip','w',zipfile.ZIP_DEFLATED) as z:
            for f in sorted(p for p in stage.rglob('*') if p.is_file()): z.write(f,f.relative_to(stage))
        outputs=['hoek-windows-x64.zip']
        if not args.zip_only:
            nsis=args.makensis or shutil.which('makensis')
            if not nsis and os.name=='nt':
                for parent in (os.environ.get('ProgramFiles(x86)'),os.environ.get('ProgramFiles')):
                    if parent and (Path(parent)/'NSIS/makensis.exe').is_file(): nsis=str(Path(parent)/'NSIS/makensis.exe'); break
            if not nsis: raise RuntimeError('Install NSIS 3 or give --makensis')
            prefix='/' if os.name=='nt' else '-'
            a=['V3',f'DVERSION={version}',f'DSTAGE={stage}',f'DOUT={dist / "Hoek-Setup.exe"}']
            if key: a.append('DSIGNED_FEED')
            subprocess.run([nsis,*[prefix+x for x in a],str(ROOT/'installer/hoek.nsi')],check=True)
            outputs += ['Hoek-Setup.exe']
        checksums=''.join(f"{hashlib.sha256((dist/f).read_bytes()).hexdigest()}  {f}\n" for f in outputs)
        (dist/'SHA256SUMS.txt').write_bytes(checksums.encode('ascii')); print(checksums,end='')
if __name__=='__main__': main()
