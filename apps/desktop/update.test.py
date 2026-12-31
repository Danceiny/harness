"""Exercise the default DMG or SIGNED=1 ZIP updater in an isolated macOS GUI session."""
import hashlib
import os
import plistlib
import shutil
import subprocess
import tempfile
import time
from pathlib import Path


def run(*args):
    return subprocess.run(args, check=True, stdout=subprocess.PIPE, timeout=900).stdout


def edit(file, old, new):
    source = file.read_text()
    assert old in source
    file.write_text(source.replace(old, new))


def bundle(root, binary, version):
    app = root / 'Harness.app'
    folder = app / 'Contents/MacOS'
    folder.mkdir(parents=True)
    shutil.copy(binary, folder / 'harness-desktop')
    shutil.copy(work / 'stub', folder / 'harness')
    (folder.parent / 'Info.plist').write_bytes(plistlib.dumps(dict(
        CFBundleIdentifier=identifier, CFBundlePackageType='APPL',
        CFBundleExecutable='harness-desktop', CFBundleShortVersionString=version)))
    run('codesign', '-fs', '-', folder / 'harness')
    run('codesign', '-fs', '-', app)
    return app


def exercise():
    desktop = work / 'desktop'
    desktop.mkdir()
    for name in ['src', 'capabilities', 'icons']:
        shutil.copytree(source / name, desktop / name)
    for name in ['Cargo.lock', 'Cargo.toml', 'build.rs', 'tauri.conf.json']:
        shutil.copy(source / name, desktop / name)
    shutil.copytree(source.parent / 'workbench', work / 'workbench')
    for file in ['tauri.conf.json', 'src/install_update.rs']:
        edit(desktop / file, 'local.harness.desk', identifier)
    edit(desktop / 'src/update.rs', '"/usr/bin/curl"', 'concat!(env!("UPDATE_FIXTURE"), "/curl")')
    edit(desktop / 'src/main.rs', 'update::Updates::start(handle.clone());', """
    update::Updates::start(handle.clone());
    let test = handle.clone();
    std::thread::spawn(move || {
        let updater = test.state::<update::Updates>();
        let case = std::env::var("CASE").unwrap();
        if case == "reinstall" {
            assert!(!updater.automatic.is_checked().unwrap());
            updater.request(&test, true);
        }
        loop {
            let label = updater.item.text().unwrap();
            if label.contains("Restart Now") || label.contains("Retry") {
                println!("menu: {label}");
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if case == "opt-out" {
            updater.automatic.set_checked(false).unwrap();
            updater.toggle(&test);
        }
        let window = test.get_webview_window("main").unwrap();
        window.close().unwrap();
        while window.is_visible().unwrap() { std::thread::sleep(Duration::from_millis(50)); }
        println!("window hidden");
        if case == "reinstall" {
            updater.request(&test, true);
        } else {
            test.exit(0);
        }
    });
    """)
    # Simulate macOS returning a failed eject after a successful unmount.
    edit(desktop / 'src/install_update.rs', '"/usr/bin/hdiutil"',
         'concat!(env!("UPDATE_FIXTURE"), "/hdiutil")')
    hdiutil = work / 'hdiutil'
    hdiutil.write_text("""#!/bin/sh
/usr/bin/hdiutil "$@" || exit $?
if [ "$1" = detach ] && [ "$CASE" = quit ]; then
  touch "$UPDATE_FIXTURE/unmounted"
  exit 1
fi
exit 0
""")
    hdiutil.chmod(0o700)
    curl = work / 'curl'
    curl.write_text('''#!/bin/bash
echo "${!#}" >> "$UPDATE_FIXTURE/requests"
case "${!#}" in
  https://api.github.com/repos/Danceiny/harness/releases*)
    echo '[{"tag_name":"desktop-v99.0.0","draft":false,"prerelease":false}]' ;;
  */desktop-v99.0.0/Harness-"$ARCH".app.zip.sig) cat "$UPDATE_FIXTURE/sig" ;;
  */desktop-v99.0.0/Harness-"$ARCH".app.zip)
    cat "$UPDATE_FIXTURE/update.zip"
    if [[ $CASE == tampered ]]; then echo corrupt; fi ;;
  */desktop-v99.0.0/Harness-"$ARCH".dmg.sha256) cat "$UPDATE_FIXTURE/update.dmg.sha256" ;;
  */desktop-v99.0.0/Harness-"$ARCH".dmg)
    cat "$UPDATE_FIXTURE/update.dmg"
    if [[ $CASE == tampered ]]; then echo corrupt; fi ;;
  *) exit 1 ;;
esac
''')
    curl.chmod(0o700)
    with (desktop / 'Cargo.toml').open('a') as manifest:
        manifest.write('\n[[bin]]\nname="harness-update-test"\npath="src/main.rs"\n')
    ssl = '/usr/bin/openssl'
    os.environ.pop('HARNESS_UPDATE_PRIVATE_KEY', None)
    os.environ.pop('HARNESS_UPDATE_PUBLIC_KEY', None)
    signed = os.environ.get('SIGNED') == '1'
    if signed:
        run(ssl, 'genrsa', '-out', work / 'key', '2048')
        os.environ['HARNESS_UPDATE_PUBLIC_KEY'] = run(ssl, 'rsa', '-in', work / 'key', '-pubout').decode()
    out = source.parents[1] / 'target'
    target = ['--target', 'x86_64-apple-darwin'] if arch != os.uname().machine else []
    run('cargo', 'build', '--locked', '--manifest-path', desktop / 'Cargo.toml',
        '--bin', 'harness-update-test', '--target-dir', out, '-j', '3', *target)
    if target:
        out /= target[-1]
    marker = work / 'launch'
    (work / 'stub.c').write_text(f'''#include <stdio.h>
int main(void) {{
  FILE *f = fopen("{marker}", "a");
  if (!f) return 1;
  fputs("started", f);
  return fclose(f);
}}''')
    run('clang', '-arch', arch, work / 'stub.c', '-o', work / 'stub')
    new = bundle(work / 'payload', work / 'stub', '99.0.0')
    if signed:
        run('ditto', '-c', '-k', '--keepParent', new, work / 'update.zip')
        run(ssl, 'dgst', '-sha256', '-sign', work / 'key', '-out', work / 'sig', work / 'update.zip')
    else:
        (new.parent / 'Applications').symlink_to('/Applications')
        dmg = work / 'update.dmg'
        run('hdiutil', 'create', '-volname', 'Harness', '-srcfolder', new.parent, '-format', 'UDZO', dmg)
        digest = hashlib.sha256(dmg.read_bytes()).hexdigest()
        (work / 'update.dmg.sha256').write_text(f'{digest}  Harness-{arch}.dmg\n')
    for case in ['tampered', 'quit', 'opt-out', 'reinstall']:
        requests = work / 'requests'
        requests.write_text('')
        os.environ['CASE'] = case
        app = bundle(work / case, out / 'debug/harness-update-test', '0.0.1')
        result = subprocess.run([app / 'Contents/MacOS/harness-desktop'], check=True,
                                stdout=subprocess.PIPE, timeout=120)
        assert b'window hidden' in result.stdout
        urls = requests.read_text()
        suffix = '.app.zip' if signed else '.dmg'
        proof = '.sig' if signed else '.sha256'
        assert f'Harness-{arch}{suffix}\n' in urls
        assert f'Harness-{arch}{suffix}{proof}\n' in urls
        assert ('.dmg' if signed else '.app.zip') not in urls, urls
        if not signed and case == 'quit':
            assert (work / 'unmounted').exists()
        if case == 'tampered':
            assert b'Retry' in result.stdout
        if case == 'reinstall':
            assert b'available' in result.stdout
        version = plistlib.loads((app / 'Contents/Info.plist').read_bytes())['CFBundleShortVersionString']
        print(arch, case, result.stdout.decode().strip(), '->', version, flush=True)
        assert version == ('0.0.1' if case in ('tampered', 'opt-out') else '99.0.0')
        if case != 'reinstall':
            assert not marker.exists()
    for _ in range(200):
        if marker.exists() and marker.stat().st_size:
            break
        time.sleep(.1)
    assert marker.read_text() == 'started'
    print(arch, 'replacement launched once')


if __name__ == '__main__':
    source = Path(__file__).resolve().parent
    identifier = f'local.harness.testupdate{os.getpid()}'
    arch = os.environ.get('ARCH', os.uname().machine)
    assert arch in (os.uname().machine, 'x86_64')
    with tempfile.TemporaryDirectory() as folder:
        work = Path(folder)
        (work / 'home').mkdir()
        os.environ.setdefault('CARGO_HOME', str(Path.home() / '.cargo'))
        os.environ.setdefault('RUSTUP_HOME', str(Path.home() / '.rustup'))
        os.environ.update(HOME=str(work / 'home'), HARNESS_HOME=str(work / 'state'),
                          HARNESS_BIN='/usr/bin/false', UPDATE_FIXTURE=folder, ARCH=arch,
                          GIT_CONFIG_GLOBAL='/dev/null', GIT_CONFIG_NOSYSTEM='1')
        exercise()
