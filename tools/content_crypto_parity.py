"""Bidirectional file/password/recovery compatibility against the unmodified pinned JVM."""
import argparse
import base64
import json
import os
from pathlib import Path
import subprocess
import tempfile
from cloud_conformance import Bridge

ROOT = Path(__file__).resolve().parent.parent
CHUNK = 1024 * 1024

def encoded(data):
    return base64.b64encode(data).decode()

def conformance(bridges, directory):
    key = encoded(bytes(range(32)))
    scope = '位置/😀/scope'
    anchor = '00010203-0405-4607-8809-0a0b0c0d0e0f'
    common = dict(key=key, scope=scope)
    plain = directory/'original'
    cipher = directory/'cipher'
    target = directory/'target'
    previous = b'keep existing target'
    for source_name, source in bridges.items():
        other_name = 'rust' if source_name == 'jvm' else 'jvm'
        other = bridges[other_name]
        for size in (0, 17, CHUNK, 2*CHUNK+13):
            data = bytes(n % 251 for n in range(size))
            plain.write_bytes(data)
            source.call('encrypt', source=str(plain), destination=str(cipher), **common)
            ciphertext = cipher.read_bytes()
            assert len(ciphertext) == 160+size+20*((size+CHUNK-1)//CHUNK)
            target.write_bytes(previous)
            other.call('decrypt', source=str(cipher), destination=str(target), **common)
            assert target.read_bytes() == data
            if size == 2*CHUNK+13:
                corruptions = []
                for length in (0, 123, 124, len(ciphertext)-1):
                    corruptions.append(ciphertext[:length])
                for offset in (0, 11, 15, 32, 64, 76, 124, 128, len(ciphertext)-1):
                    bad = bytearray(ciphertext); bad[offset] ^= 1; corruptions.append(bytes(bad))
                corruptions.append(ciphertext+b'\0')
                frame = CHUNK+20
                corruptions.append(ciphertext[:124]+ciphertext[124+frame:124+2*frame]
                                   +ciphertext[124:124+frame]+ciphertext[124+2*frame:])
                for bad in corruptions:
                    cipher.write_bytes(bad)
                    target.write_bytes(previous)
                    other.call('decrypt', status=400, source=str(cipher), destination=str(target), **common)
                    assert target.read_bytes() == previous
                    assert not list(directory.glob('.folderspan-decrypt-*'))
                cipher.write_bytes(ciphertext)
                for changed in (dict(common, key=encoded(bytes(32))), dict(common, scope='other')):
                    target.write_bytes(previous)
                    other.call('decrypt', status=400, source=str(cipher), destination=str(target), **changed)
                    assert target.read_bytes() == previous
                for limit in (1, 2, 5):
                    target.write_bytes(previous)
                    other.call('decrypt', status=400, source=str(cipher), destination=str(target),
                               cancelAfter=limit, **common)
                    assert target.read_bytes() == previous
                    assert not list(directory.glob('.folderspan-decrypt-*'))
        print(f'{source_name} -> {other_name}: content frames, rejection, cancellation, atomic publication passed', flush=True)

        for password in ('correct recovery password', '恢复材料安全口令😀pass123', '😀'*6, 'nul\0password12'):
            for version in ('v1', 'v2'):
                export_args = dict(common, password=password)
                if version == 'v2': export_args['id'] = anchor
                exported = source.call('export-'+version, **export_args)
                material = base64.b64decode(exported)
                assert len(material) == (140 if version == 'v1' else 204)
                recovered = other.call('import-'+version, bytes=exported, scope=scope, password=password)
                assert recovered == (key if version == 'v1' else dict(key=key, id=anchor))
                other.call('import-'+version, status=400, bytes=exported, scope='wrong', password=password)
                if version == 'v2':
                    bad = bytearray(material); bad[156] ^= 1
                    other.call('import-v2', status=400, bytes=encoded(bad), scope=scope, password=password)
            descriptor = source.call('create-password', id=anchor, key=key, password=password)
            assert len(base64.b64decode(descriptor)) == 124
            assert other.call('password-id', bytes=descriptor) == anchor
            assert other.call('unlock-password', bytes=descriptor, password=password) == dict(key=key, id=anchor)
            assert other.call('unlock-password', status=400, bytes=descriptor, password='wrong') == 'UnlockFailed'
            bad = bytearray(base64.b64decode(descriptor)); bad[12] ^= 1
            assert other.call('unlock-password', status=400, bytes=encoded(bad), password=password) == 'UnlockFailed'
            bad = bytearray(base64.b64decode(descriptor)); bad[11] = 2
            assert other.call('unlock-password', status=400, bytes=encoded(bad), password=password) == 'UnsupportedFormat'
            assert other.call('unlock-password', status=400, bytes=encoded(bad[:-1]), password=password) == 'DamagedLocation'
        print(f'{source_name} -> {other_name}: v1/v2 recovery, password envelope and UTF-16/Unicode/NUL passwords passed', flush=True)
    for name, bridge in bridges.items():
        for password in ('short', '😀'*513):
            bridge.call('create-password', status=400, id=anchor, key=key, password=password)
        bridge.call('encrypt', status=400, source=str(plain), destination=str(cipher), key=key, scope='')
        bridge.call('encrypt', status=400, source=str(plain), destination=str(cipher), key=key, scope='😀'*1025)
        print(f'{name}: scope and password limits passed', flush=True)
    # Pinned independent Node-generated vectors check a third implementation.
    v1 = json.loads((ROOT/'tests/fixtures/storage-content-v1-vector.json').read_text())
    v2 = json.loads((ROOT/'tests/fixtures/storage-content-classification-v2-vector.json').read_text())
    cipher.write_bytes(bytes.fromhex(v1['ciphertextHex']))
    for name, bridge in bridges.items():
        args = dict(key=encoded(bytes.fromhex(v1['locationKeyHex'])), scope=v1['scope'])
        bridge.call('decrypt', source=str(cipher), destination=str(target), **args)
        assert target.read_bytes() == bytes.fromhex(v1['plaintextHex'])
        for material, password in (('recoveryHex', 'recoveryPassword'), ('recoveryUnicodeHex', 'recoveryUnicodePassword')):
            assert bridge.call('import-v1', bytes=encoded(bytes.fromhex(v1[material])),
                               scope=v1['scope'], password=v1[password]) == args['key']
        assert bridge.call('import-v2', bytes=encoded(bytes.fromhex(v2['recoveryV2Hex'])),
                           scope=v2['scope'], password=v2['recoveryPassword']) == dict(key=args['key'], id=v2['anchor'])
        print(f'{name}: independent Node v1/v2 vectors passed', flush=True)

def history_contract(bridges):
    import copy
    import hashlib
    import hmac
    def identity(n): return f'{n:08x}-0000-4000-8000-000000000000'
    vault = identity(1)
    key_bytes = bytes(range(32))
    key = encoded(key_bytes)
    def record(n, name, kind='File', **changes):
        value = dict(version=1, vaultId=vault, operationId=identity(n), entryId=identity(n+1),
                     parentId=vault, name=name, parents=[], kind=kind, objectId=identity(n+2) if kind == 'File' else '',
                     ciphertextLength=160 if kind == 'File' else 0,
                     ciphertextDigest='cd'*32 if kind == 'File' else '', size=0, updatedDate=0, ordinaryDirectory=None)
        value.update(changes)
        return value
    root = record(1, '', kind='Root', entryId=vault, parentId='', ciphertextDigest='ab'*32)
    a = record(10, 'a')
    b = record(20, 'b')
    def revision(value, n, **changes):
        result = dict(value, operationId=identity(n), parents=[value['operationId']])
        result.update(changes)
        return result
    first, second = revision(a, 30), revision(a, 40)
    merged = revision(first, 50, parents=[first['operationId'], second['operationId']])
    deletion = revision(a, 60, kind='Delete', objectId='', ciphertextLength=0, ciphertextDigest='')
    directory = record(70, 'before', kind='Directory')
    child = record(80, 'child', parentId=directory['entryId'])
    rename = revision(directory, 90, name='after')
    binding = dict(relativePath='ordinary/sub', reference=dict(id='native', parentId='', ancestorId='', ancestorPath='', content=None))
    ordinary = record(100, 'ordinary', kind='Directory', ordinaryDirectory=binding)
    for name, source in bridges.items():
        other = bridges['rust' if name == 'jvm' else 'jvm']
        for value in (root, a, directory, ordinary, record(110, '新 😀 .txt ')):
            blob = source.call('encode-commit', key=key, record=value)
            data = base64.b64decode(blob)
            assert data[:8] == b'FSPANCMT'
            assert other.call('decode-commit', bytes=blob, key=key, id=vault) == value
            assert other.call('decode-commit', bytes=blob, key=key, id=identity(2), status=400) == 'DamagedLocation'
            for offset in (0, 11, 12, 15, 16, len(data)-1):
                bad = bytearray(data); bad[offset] ^= 1
                assert other.call('decode-commit', bytes=encoded(bad), key=key, id=vault, status=400) == (
                    'UnsupportedFormat' if offset in (0, 11) else 'DamagedLocation')
            for bad in (data[:47], data[:-1], data+b'\0'):
                assert other.call('decode-commit', bytes=encoded(bad), key=key, id=vault, status=400) == 'DamagedLocation'
        # Authenticated but invalid payloads still fail schema validation.
        payload = json.dumps(dict(a, unexpected=True), separators=(',', ':')).encode()
        prefix = b'FSPANCMT'+(1).to_bytes(4, 'big')+len(payload).to_bytes(4, 'big')+payload
        auth_key = hmac.digest(key_bytes, b'FolderSpan commit authentication v1\0', hashlib.sha256)
        signature = hmac.digest(auth_key, prefix, hashlib.sha256)
        assert source.call('decode-commit', bytes=encoded(prefix+signature), key=key, id=vault, status=400) == 'DamagedLocation'
        assert source.call('object-scope', id=vault, objectId=identity(2)) == (
            'FolderSpan vault object v1\0'+json.dumps([vault, identity(2)], separators=(',', ':')))

        expected = [dict(entryId=x['entryId'], operationId=x['operationId'], path='/'+x['name']) for x in (a, b)]
        for records in ([root, a, b], [b, a, root]):
            assert source.call('history', id=vault, records=records) == expected
        heads = source.call('history-heads', id=vault, records=[second, root, first, a])
        assert heads[a['entryId']] == sorted([first['operationId'], second['operationId']])
        assert source.call('history', id=vault, records=[root, a, first, second], status=400) == 'Conflict'
        result = source.call('history', id=vault, records=[root, a, first, second, merged])
        assert result == [dict(entryId=a['entryId'], operationId=merged['operationId'], path='/a')]
        assert source.call('history', id=vault, records=[root, a, first, deletion], status=400) == 'Conflict'
        assert source.call('history', id=vault, records=[root, a, deletion]) == []
        result = source.call('history', id=vault, records=[root, directory, child, rename])
        assert result == [dict(entryId=directory['entryId'], operationId=rename['operationId'], path='/after'),
                          dict(entryId=child['entryId'], operationId=child['operationId'], path='/after/child')]
        removed_directory = revision(rename, 120, kind='Delete')
        cycle = dict(first, parents=[identity(130)])
        cycle_second = revision(first, 130)
        for records in ([], [a], [root, first], [root, a, a], [root, a, dict(b, parents=[a['operationId']])],
                        [root, a, cycle, cycle_second], [root, directory, child, rename, removed_directory],
                        [root, a, record(140, 'a')]):
            source.call('history', id=vault, records=records, status=400)
        for bad in ('..', ' ../ ', 'a/b', 'a\\b', 'control\u0085', '😀'*128):
            source.call('encode-commit', key=key, record=record(10, bad), status=400)
        source.call('encode-commit', key=key, record=record(10, '😀'*127))
        for bad in ('../escape', '.folderspan-vault', '/absolute', 'x//y'):
            value = copy.deepcopy(ordinary); value['ordinaryDirectory']['relativePath'] = bad
            source.call('encode-commit', key=key, record=value, status=400)
        for bad in (dict(content=dict(vaultId=vault, entryId=identity(2))), dict(ancestorPath='/elsewhere'), dict(unknown=True)):
            value = copy.deepcopy(ordinary); value['ordinaryDirectory']['reference'].update(bad)
            source.call('encode-commit', key=key, record=value, status=400)
        print(f'{name}: authenticated commit codec, revision conflicts, deletion, hierarchy and schema contract passed', flush=True)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--java-home', type=Path, required=True)
    args = parser.parse_args()
    production = os.pathsep.join(p for p in (ROOT/'.cache/jvm-classpath.txt').read_text().strip().split(os.pathsep)
                                if Path(p).exists())
    cache = Path.home()/'.gradle/caches/modules-2/files-2.1'
    compiler = str(next(cache.glob('org.jetbrains.kotlin/kotlin-compiler-embeddable/2.4.21/*/kotlin-compiler-embeddable-2.4.21.jar')))
    java = args.java_home/'bin/java'
    output = ROOT/'.cache/content-crypto-jvm-bridge'
    output.mkdir(parents=True, exist_ok=True)
    subprocess.run([java, '-Xmx512m', '-cp', compiler+os.pathsep+production,
                    'org.jetbrains.kotlin.cli.jvm.K2JVMCompiler', '-no-stdlib', '-no-reflect', '-jvm-target', '17',
                    '-classpath', production, '-Xfriend-paths='+str(ROOT/'.cache/upstream/core/build/libs/core-jvm.jar'),
                    '-d', output, ROOT/'tools/ContentCryptoContractMain.kt'], check=True, cwd=ROOT)
    with tempfile.TemporaryDirectory(prefix='content-crypto-parity-', dir=ROOT/'.cache') as temp:
        directory = Path(temp)
        commands = [
            ('jvm', [str(java), '-Xmx256m', '-cp', str(output)+os.pathsep+production,
                     'com.folderspan.service.network.ContentCryptoContractMainKt'], dict(os.environ)),
            ('rust', ['cargo', 'test', '--locked', '--lib', 'content_crypto::tests::contract_bridge', '--',
                      '--exact', '--ignored', '--nocapture'],
             {**os.environ, 'CARGO_BUILD_JOBS': '4', 'FOLDERSPAN_CONTENT_CRYPTO_BRIDGE': '1'}),
        ]
        bridges = {}
        try:
            for name, command, env in commands:
                bridges[name] = Bridge(command, ROOT, ROOT/f'.cache/content-crypto-{name}-bridge.log', env)
            conformance(bridges, directory)
            history_contract(bridges)
        finally:
            for bridge in bridges.values(): bridge.close()

if __name__ == '__main__':
    main()
