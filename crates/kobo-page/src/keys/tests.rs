//! Keys and what was made with them come from another implementation, so that
//! ours is seen to read what others write. The rest are the examples of the
//! standards.

use crate::live::{LivePage, Options};
use crate::net::Offline;
use std::time::Duration;

/// What a script on a page says, with two helpers for base 64.
fn told(script: &str) -> String {
    let mut p = LivePage::new(
        "https://example.org/",
        Options::default(),
        Box::new(Offline::new()),
    );
    p.read(&format!(
        "<script>var all = []; const say = t => all.push('' + t), s = crypto.subtle; \
         const u = t => Uint8Array.from(atob(t), c => c.charCodeAt()); \
         const b = x => btoa(String.fromCharCode(...new Uint8Array(x))); \
         const hex = x => [...new Uint8Array(x)].map(b => b.toString(16).padStart(2, 0)).join(''); \
         const un = t => Uint8Array.from(t.match(/../g) || [], b => parseInt(b, 16)); \
         const text = t => new TextEncoder().encode(t), data = text('some words to sign'); \
         (async () => {{ {script} }})().catch(e => say('!' + e))</script>"
    ));
    p.end();
    p.run(Duration::from_secs(5));
    p.eval("all.join(' ')").unwrap_or_default()
}

const RSA_KEY: &str = "\
    MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAjNpMVkWv25IbBHYzmO23f8c5go88t2IcVNb3vX/iX8hd\
    tMevI4kZhb3l2BhypaOgOLSyR8f8YmvQ34LtQDR0zLPLyM9bpQZn5P3a0SeSKvWhXvdQXOS7dXuz5vNvCEUcx//e\
    +hN+g2rKcQobv3QyM7Ns5rGvf7uZDh43A9Dh+md78Zqu2fl0sot4XTN5NLYH+U9qPvwl3L6Z3hrSt4wORdEtb/DW\
    NMwUTZI7GCDEsSchpRYUI8Aq/hfk+VFR9iB3GlnLE/te/JNAiCMgpupLfub7/+zqcOiCEWb9I6FnyRwPPwaWSaEB\
    FCJAotFDlcUNXBBvx5QtlATYikcRL8r4QwIDAQAB";
const RSA_SIGNATURE: &str = "\
    AclKtZA+bwaKlBbNa4XgqxXD6zrg3zE0f3HaQLHXirqbMG+dNNpTZq8KJGWasY7uarRMDNbG4v4moiuBR0m5co2e\
    xTbbYVmoMLbO7HdKd2yxMTy7p6MPETa6tyz1n5jl3VFHUuYjq5Lg+qklB01BMP2NDiXlR4BhAmpGbIgp2hG3RJpa\
    dktsA449eNY0hI8qrJh3aBc1EMU7AaLPKlIONi5fmKmeRaBLD8V7YhBQ1doJmL2047Pap8CnCcaAmSPpuoUiIQGk\
    ggS7HzJOGy68Br5jbOKVlgrS9+d8K/3BLKusnGHmfQwbcu1qTuzNzB9UvLhuupQoHFSlfYBocmsCig==";
const PSS_KEY: &str = "\
    MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAzfV6iftaMzY08SyeZ1fAs0yeLYNN5NgotsHR/1EOEkSE\
    FrE9tDXGtxEKyFgt41+XNhs8QeZCsa6kpGjepLc7LxSQZAUo2t8kGNeH9SBpFXk1IOTnhtdT+2zhWoKRb8CHAoUT\
    0VzTC7fqi0HNoTwKm7OjDJI+tmvGt/bVWvDp26q+bCPi2nUzWnH7TqDauBw/2icgPcwmDZHtpOKVqkiLINB5xSqJ\
    lf7Rjick4/Ys/+P9mjqWP3CNT6qxbZxvZ/Limn2YtwWGThEPxNYRNtONLGjqz5h5hsH5KkQziRSoNFqwYFg0C2kz\
    Lr/0VcXnHMcdSmmM3AkNYD72x4C7NvpJXQIDAQAB";
const PSS_SIGNATURE: &str = "\
    weQP+0Zp1zQmy81jGQ6iQUfSywdUCth29LDrAMUGNLAHk9RgQ5jWQy9LaGtN2w2JhR7AWIw3E6guwNeNmeDPXxCc\
    nNxbB9Krnhvp/LRevHplLfHW7ytzEmXbfzB0i+F2doG/HOI5gSfoAcsj2WzBZp4V6SWZ3np7ARcC75j5b/pt/fsM\
    /f/uFQooA1czEY68Nb2D+PL4L80iQ7JfY4sfGf/ATC1e/UJJ/F+yt2BG/9oUiIFIo3azSx964fEowSFTBSvrLpPm\
    GVOGE2svSoEKqsHyq3/tTFjFGUyaJCca9v13KDv12qW9kfJdxh+HWLJL9u8NSGrATcCBC7mXVBN87Q==";
/// The point, the secret and a signature.
const SMALL: [&str; 3] = [
    "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEPsdOIVOI03I4mHy1jXaPK5ZX/FxUSvI4CuMCb0gs6rEU/l+jzKHKiH31OSLKZV995HYfGu6MzyYGAxo5V1YZ5Q==",
    "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgnXm2Rjsk7LYiDbkKbsVJP3qXUbIfK5MuentRHJHueTqhRANCAAQ+x04hU4jTcjiYfLWNdo8rllf8XFRK8jgK4wJvSCzqsRT+X6PMocqIffU5IsplX33kdh8a7ozPJgYDGjlXVhnl",
    "LfW0roptnftGAVXqiuz52u4QfG9T0t9fNzvS83sz+x9GiWYzrCHnsp5CkvwavRo7bkijM3Natsk+iGRgqIl1cA==",
];
/// The point, the secret and a signature.
const LARGE: [&str; 3] = [
    "MHYwEAYHKoZIzj0CAQYFK4EEACIDYgAEykpkk/N1be/uhCl4ocDQW9Vp3BkOpyr//Jy2JAZvRaYEuQ5lLgGxz/JHRaI+JyMhS2/ZkfTpoED6fdbCWXpPX0sRe4KGjU72hW1pMeIP8TcbTj0rZ3OHeazMngYeVKnQ",
    "MIG2AgEAMBAGByqGSM49AgEGBSuBBAAiBIGeMIGbAgEBBDDjP4hNJK6QXJGzOqTQZAGttN7uTiEqDDDygoOMkchy6hRxWszmdiJA6YmwZyctQU6hZANiAATKSmST83Vt7+6EKXihwNBb1WncGQ6nKv/8nLYkBm9FpgS5DmUuAbHP8kdFoj4nIyFLb9mR9OmgQPp91sJZek9fSxF7goaNTvaFbWkx4g/xNxtOPStnc4d5rMyeBh5UqdA=",
    "sPV1dfKCiU2Yiz2VSubk8fgqih8de1OJQmw6VUpATx8wcfOtwaPpCXfHNn64RqhJzRtA+SlIL+2QUIVPu4t+hhpuKFlsnQSO5K1D2kNInPuCqvvRcgZH3dQ27aqv18zd",
];
/// One point, the other secret and what they have in common.
const SHARED: [&str; 3] = [
    "BAh2p2nWXGD3iNS4alm3DBLmQ9ZxYLywsHW/BW5GJBXaKXeRKBMB5qSD9Vvc2gzA9AQHu/QZ5uZDXAmJiEZXd20=",
    "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgMSiyhqniVaNi8gTDJtF0zExVC2CjyCFvzbUqqIbl+I+hRANCAAS8/34m4VTgt5w7kb7UYdURzs3hHD8jzzrY0FKCHrHvI5QqbsVvZAu17ekQm/EOHVZ2J0+5zXTxLOysAf+fftlc",
    "F6tOGxpMc05vSirqs5YO1grnlmgoLFV8fDa5yJDv7JE=",
];

#[test]
fn signatures_of_others_are_known_by_their_public_keys() {
    let script = format!(
        "for (const [n, h, k, g] of [['RSASSA-PKCS1-v1_5', 'SHA-256', '{RSA_KEY}', '{RSA_SIGNATURE}'], \
         ['RSA-PSS', 'SHA-384', '{PSS_KEY}', '{PSS_SIGNATURE}']]) {{ \
         const key = await s.importKey('spki', u(k), {{ name: n, hash: h }}, true, ['verify']); \
         const how = {{ name: n, saltLength: 32 }}; \
         say(await s.verify(how, key, u(g), data)); say(await s.verify(how, key, u(g), text('x'))); \
         say(b(await s.exportKey('spki', key)) == k); \
         const j = await s.exportKey('jwk', key); say(j.alg + j.e + key.algorithm.modulusLength); \
         const again = await s.importKey('jwk', j, {{ name: n, hash: h }}, true, ['verify']); \
         say(await s.verify(how, again, u(g), data)) }}"
    );
    assert_eq!(
        told(&script),
        "true false true RS256AQAB2048 true true false true PS384AQAB2048 true"
    );
}

#[test]
fn keys_on_curves_sign_and_go_through_every_form() {
    for (curve, [point, secret, signature]) in [("P-256", SMALL), ("P-384", LARGE)] {
        let script = format!(
            "const a = {{ name: 'ECDSA', namedCurve: '{curve}' }}, h = {{ name: 'ECDSA', hash: 'SHA-256' }}; \
             const p = await s.importKey('spki', u('{point}'), a, true, ['verify']); \
             const k = await s.importKey('pkcs8', u('{secret}'), a, true, ['sign']); \
             say(await s.verify(h, p, u('{signature}'), data)); \
             say(await s.verify(h, p, await s.sign(h, k, data), data)); \
             say(await s.verify(h, p, await s.sign(h, k, data), text('other'))); \
             say(b(await s.exportKey('spki', p)) == '{point}'); \
             say(b(await s.exportKey('pkcs8', k)) == '{secret}'); \
             const j = await s.importKey('jwk', await s.exportKey('jwk', k), a, false, ['sign']); \
             say(await s.verify(h, p, await s.sign(h, j, data), data)); \
             await s.exportKey('jwk', j).catch(e => say(e.name)); \
             const n = await s.generateKey(a, false, ['sign', 'verify']); \
             say(await s.verify(h, n.publicKey, await s.sign(h, n.privateKey, data), data)); \
             say(n.privateKey.type + n.privateKey.usages + n.publicKey.usages)"
        );
        assert_eq!(
            told(&script),
            "true true false true true true InvalidAccessError true privatesignverify"
        );
    }
}

#[test]
fn two_who_know_a_secret_each_come_to_the_same() {
    let [point, secret, shared] = SHARED;
    let script = format!(
        "const a = {{ name: 'ECDH', namedCurve: 'P-256' }}; \
         const p = await s.importKey('raw', u('{point}'), a, true, []); \
         const k = await s.importKey('pkcs8', u('{secret}'), a, true, ['deriveBits', 'deriveKey']); \
         const how = {{ name: 'ECDH', public: p }}; \
         say(b(await s.deriveBits(how, k, 256)) == '{shared}'); \
         say((await s.deriveBits(how, k, null)).byteLength); \
         const g = await s.deriveKey(how, k, {{ name: 'AES-GCM', length: 256 }}, true, ['encrypt']); \
         say(b(await s.exportKey('raw', g)) == '{shared}'); say(JSON.stringify(g.algorithm)); \
         await s.deriveBits(how, k, 512).catch(e => say(e.name))"
    );
    assert_eq!(
        told(&script),
        "true 32 true {\"name\":\"AES-GCM\",\"length\":256} OperationError"
    );
}

/// The examples of NIST's SP 800-38A and of the paper that GCM comes from.
#[test]
fn ciphers_give_what_the_standards_say() {
    let script = "const raw = (k, n, ...uses) => s.importKey('raw', un(k), n, false, uses); \
         const k = '2b7e151628aed2a6abf7158809cf4f3c', d = un('6bc1bee22e409f96e93d7e117393172a'); \
         const cbc = await raw(k, 'AES-CBC', 'encrypt', 'decrypt'), ctr = await raw(k, 'AES-CTR', 'encrypt'); \
         const iv = un('000102030405060708090a0b0c0d0e0f'); \
         const c = await s.encrypt({ name: 'AES-CBC', iv }, cbc, d); say(hex(c).slice(0, 32)); \
         say(hex(await s.decrypt({ name: 'aes-cbc', iv }, cbc, c)) == hex(d)); \
         const counter = un('f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff'); \
         say(hex(await s.encrypt({ name: 'AES-CTR', counter, length: 64 }, ctr, d))); \
         const g = await raw('feffe9928665731c6d6a8f9467308308', 'AES-GCM', 'encrypt', 'decrypt'); \
         const how = { name: 'AES-GCM', iv: un('cafebabefacedbaddecaf888') }; \
         const m = un('d9313225f88406e5a55909c5aff5269a'); const e = await s.encrypt(how, g, m); \
         say(hex(e).slice(0, 32)); say(hex(await s.decrypt(how, g, e)) == hex(m)); \
         const short = { ...how, tagLength: 96, additionalData: iv }; \
         const f = await s.encrypt(short, g, m); say(f.byteLength); \
         say(hex(await s.decrypt(short, g, f)) == hex(m)); \
         await s.decrypt(how, g, f).catch(e => say(e.name));";
    assert_eq!(
        told(script),
        "7649abac8119b246cee98e9b12e9197d true 874d6191b620e3261bef6864990db6ce \
         42831ec2217774244b7221b784d0d49c true 28 true OperationError"
    );
}

/// The examples of RFC 4231, RFC 5869 and RFC 6070.
#[test]
fn secrets_are_made_of_others_as_the_standards_say() {
    let script = "const h = await s.importKey('raw', text('Jefe'), { name: 'HMAC', hash: 'SHA-256' }, \
         false, ['sign', 'verify']); const m = text('what do ya want for nothing?'); \
         const g = await s.sign('HMAC', h, m); say(hex(g).slice(0, 16)); \
         say(await s.verify('HMAC', h, g, m)); \
         const k = await s.importKey('raw', un('0b'.repeat(22)), 'HKDF', false, ['deriveBits']); \
         say(hex(await s.deriveBits({ name: 'HKDF', hash: 'SHA-256', \
         salt: un('000102030405060708090a0b0c'), info: un('f0f1f2f3f4f5f6f7f8f9') }, k, 336)).slice(0, 16)); \
         const p = await s.importKey('raw', text('password'), 'PBKDF2', false, ['deriveBits']); \
         say(hex(await s.deriveBits({ name: 'PBKDF2', hash: 'SHA-1', salt: text('salt'), \
         iterations: 4096 }, p, 160)));";
    assert_eq!(
        told(script),
        "5bdcc146bf60754e true 3cb25f25faacd57a 4b007901b765489abead49d926f721d065a429c1"
    );
}

/// The example of RFC 3394 and a key in the form of text.
#[test]
fn keys_travel_in_other_keys() {
    let script = "const w = await s.importKey('raw', un('000102030405060708090a0b0c0d0e0f'), 'AES-KW', \
         false, ['wrapKey', 'unwrapKey']); \
         const k = await s.importKey('raw', un('00112233445566778899aabbccddeeff'), 'AES-GCM', true, \
         ['encrypt', 'wrapKey', 'unwrapKey']); const t = await s.wrapKey('raw', k, w, 'AES-KW'); \
         say(hex(t)); const o = await s.unwrapKey('raw', t, w, 'AES-KW', 'AES-CBC', true, ['decrypt']); \
         say(hex(await s.exportKey('raw', o))); const how = { name: 'AES-GCM', iv: new Uint8Array(12) }; \
         const j = await s.unwrapKey('jwk', await s.wrapKey('jwk', o, k, how), k, how, 'AES-CBC', true, \
         ['decrypt']); say(JSON.stringify(await s.exportKey('jwk', j)));";
    assert_eq!(
        told(script),
        "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5 00112233445566778899aabbccddeeff \
         {\"alg\":\"A128CBC\",\"ext\":true,\"k\":\"ABEiM0RVZneImaq7zN3u_w\",\
         \"key_ops\":[\"decrypt\"],\"kty\":\"oct\"}"
    );
}

#[test]
fn a_key_does_only_what_it_was_made_for() {
    let script = "const bad = p => p.then(() => say('!'), e => say(e.name)); \
         const k = await s.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt']); \
         const iv = new Uint8Array(12); await bad(s.decrypt({ name: 'AES-GCM', iv }, k, iv)); \
         await bad(s.encrypt({ name: 'AES-CBC', iv: new Uint8Array(16) }, k, iv)); \
         await bad(s.exportKey('raw', k)); await bad(s.generateKey('moon', true, [])); \
         await bad(s.generateKey({ name: 'AES-GCM', length: 256 }, true, ['sign'])); \
         await bad(s.generateKey({ name: 'AES-GCM', length: 100 }, true, ['encrypt'])); \
         await bad(s.importKey('raw', iv, 'AES-GCM', true, ['encrypt'])); \
         await bad(s.importKey('raw', iv, 'PBKDF2', false, ['fly'])); \
         await bad(s.importKey('raw', iv, 'PBKDF2', false, ['encapsulateKey'])); \
         const c = structuredClone(k); say(c instanceof CryptoKey && c.extractable); \
         say((await s.encrypt({ name: 'AES-GCM', iv }, c, iv)).byteLength);";
    assert_eq!(
        told(script),
        "InvalidAccessError InvalidAccessError InvalidAccessError NotSupportedError SyntaxError \
         OperationError DataError TypeError SyntaxError false 28"
    );
}

/// The fifth example of the paper that GCM comes from.
#[test]
fn a_start_of_any_length_goes_with_gcm() {
    let script = "const k = await s.importKey('raw', un('feffe9928665731c6d6a8f9467308308'), 'AES-GCM', \
         false, ['encrypt', 'decrypt']); const how = { name: 'AES-GCM', iv: un('cafebabefacedbad'), \
         additionalData: un('feedfacedeadbeeffeedfacedeadbeefabaddad2') }; \
         const m = un('d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a72' \
         + '1c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39'); \
         const c = await s.encrypt(how, k, m); say(hex(c).slice(0, 16)); say(hex(c).slice(-32)); \
         say(hex(await s.decrypt(how, k, c)) == hex(m)); new Uint8Array(c)[3] ^= 1; \
         await s.decrypt(how, k, c).catch(e => say(e.name)); how.iv = new Uint8Array(0); \
         await s.encrypt(how, k, m).catch(e => say(e.name));";
    assert_eq!(
        told(script),
        "61353b4c2806934a 3612d2e79e3b0785561be14aaca2fccb true OperationError OperationError"
    );
}

#[test]
fn data_is_taken_as_it_is_once_the_algorithm_has_been_read() {
    let script = "const k = await s.importKey('raw', new Uint8Array(16), 'AES-GCM', true, ['encrypt']); \
         const iv = new Uint8Array(12), d = new Uint8Array(4), e = new Uint8Array(4).fill(7); \
         const plain = async d => hex(await s.encrypt({ name: 'AES-GCM', iv }, k, d)); \
         const p = s.encrypt({ name: 'AES-GCM', get iv() { d.fill(7); return iv } }, k, d); \
         d.fill(9); say(hex(await p) == await plain(e)); \
         const gone = new Uint8Array(4); \
         const q = s.encrypt({ get name() { structuredClone(gone, { transfer: [gone.buffer] }); \
         return 'AES-GCM' }, iv }, k, gone); say((await q).byteLength); \
         Object.prototype.toJSON = () => say('seen'); \
         say((await s.wrapKey('jwk', k, await s.importKey('raw', d.buffer.transfer(16), 'AES-GCM', false, \
         ['wrapKey']), { name: 'AES-GCM', iv })).byteLength)";
    assert_eq!(told(script), "true 16 107");
}

#[test]
fn a_key_for_hmac_may_end_within_a_byte() {
    let script = "const a = { name: 'HMAC', hash: 'SHA-256', length: 12 }; \
         const k = await s.importKey('raw', un('ffff'), a, true, ['sign']); \
         say(k.algorithm.length + hex(await s.exportKey('raw', k))); \
         await s.importKey('raw', un('ff'), a, true, ['sign']).catch(e => say(e.name)); \
         say(hex(await s.exportKey('raw', await s.generateKey(a, true, ['sign']))).at(-1)); \
         await s.importKey('jwk', { kty: 'oct', k: 'AAAA', key_ops: ['sign', 'sign'] }, \
         { name: 'HMAC', hash: 'SHA-1' }, true, ['sign']).catch(e => say(e.name))";
    assert_eq!(told(script), "12fff0 DataError 0 DataError");
}

#[test]
fn a_new_key_for_rsa_works_in_every_form() {
    let script = "const a = { name: 'RSA-OAEP', hash: 'SHA-256', modulusLength: 1024, \
         publicExponent: new Uint8Array([1, 0, 1]) }; const all = ['encrypt', 'decrypt', 'wrapKey', 'unwrapKey']; \
         const { publicKey: p, privateKey: k } = await s.generateKey(a, true, all); \
         say(k.type + k.usages + k.algorithm.modulusLength + p.usages); \
         const c = await s.encrypt('RSA-OAEP', p, data); \
         for (const f of ['pkcs8', 'jwk']) { \
         const again = await s.importKey(f, await s.exportKey(f, k), a, false, ['decrypt']); \
         say(hex(await s.decrypt('RSA-OAEP', again, c)) == hex(data)); \
         await s.exportKey(f, again).catch(e => say(e.name)) } \
         new Uint8Array(c)[9] ^= 1; await s.decrypt('RSA-OAEP', k, c).catch(e => say(e.name)); \
         for (const n of ['RSA-PSS', 'RSASSA-PKCS1-v1_5']) { \
         const how = { name: n, hash: 'SHA-1', saltLength: 8 }, j = await s.exportKey('jwk', k); \
         delete j.alg; delete j.key_ops; delete j.use; \
         const own = await s.importKey('jwk', j, how, true, ['sign']); delete j.d; \
         const open = await s.importKey('jwk', j, how, true, ['verify']); \
         const g = await s.sign(how, own, data); say(await s.verify(how, open, g, data)); \
         new Uint8Array(g)[9] ^= 1; say(await s.verify(how, open, g, data)) } \
         await s.generateKey({ ...a, publicExponent: new Uint8Array([2]) }, true, all).catch(e => say(e.name)); \
         await s.generateKey({ ...a, modulusLength: 1e6 }, true, all).catch(e => say(e.name)); \
         await s.generateKey(a, true, ['sign']).catch(e => say(e.name))";
    assert_eq!(
        told(script),
        "privatedecrypt,unwrapKey1024encrypt,wrapKey true InvalidAccessError true InvalidAccessError \
         OperationError true false true false OperationError OperationError SyntaxError"
    );
}

/// On a slow machine it takes seconds, for which nothing else must stand still.
#[test]
fn the_page_goes_on_while_a_key_for_rsa_is_looked_for() {
    // Now and then one is found at once, and there is nothing to go on beside.
    let script = "let ticks = 0; const t = setInterval(() => ++ticks, 1); \
         for (let i = 0; i < 6 && ticks < 2; i++) { ticks = 0; \
         await s.generateKey({ name: 'RSA-PSS', hash: 'SHA-256', modulusLength: 2048, \
         publicExponent: new Uint8Array([1, 0, 1]) }, false, ['sign']) } clearInterval(t); say(ticks > 1)";
    assert_eq!(told(script), "true");
}

/// The second example of RFC 8032.
#[test]
fn keys_on_the_twisted_curve_sign_and_share_as_the_standards_say() {
    let script = "const web = h => btoa(String.fromCharCode(...un(h))).replaceAll('+', '-')\
         .replaceAll('/', '_').replace('=', ''); \
         const get = (crv, d, x, ...uses) => s.importKey('jwk', { kty: 'OKP', crv, d: web(d), x: web(x) }, \
         crv, true, uses); const open = '3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c'; \
         const k = await get('Ed25519', '4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb', \
         open, 'sign'); const p = await s.importKey('raw', un(open), 'Ed25519', true, ['verify']); \
         const g = await s.sign('Ed25519', k, un('72')); say(hex(g).slice(0, 16)); \
         say(await s.verify('Ed25519', p, g, un('72'))); say(await s.verify('Ed25519', p, g, un('73'))); \
         const again = await s.importKey('pkcs8', await s.exportKey('pkcs8', k), 'Ed25519', false, ['sign']); \
         say(hex(await s.sign('Ed25519', again, un('72'))) == hex(g)); \
         const zero = await s.importKey('raw', new Uint8Array(32), 'Ed25519', true, ['verify']); \
         say(await s.verify('Ed25519', zero, new Uint8Array(64), data)); \
         const a = await get('X25519', open, open, 'deriveBits').catch(e => e.name); say(a); \
         const { privateKey: m, publicKey: n } = await s.generateKey('X25519', false, ['deriveBits']); \
         const { privateKey: t, publicKey: u } = await s.generateKey('X25519', false, ['deriveBits']); \
         const one = await s.deriveBits({ name: 'X25519', public: u }, m, 256); \
         const two = await s.deriveBits({ name: 'X25519', public: n }, t, null); \
         say(hex(one) == hex(two)); const none = await s.importKey('raw', new Uint8Array(32), 'X25519', true, []); \
         await s.deriveBits({ name: 'X25519', public: none }, m, 256).catch(e => say(e.name))";
    assert_eq!(
        told(script),
        "92a009a9f0d4cab8 true false true false DataError true OperationError"
    );
}

/// The digests are shorter than a number of this curve, and its numbers do not
/// fill their last byte.
#[test]
fn the_longest_curve_signs_and_shares_too() {
    let script = "const a = { name: 'ECDSA', namedCurve: 'P-521' }, h = { name: 'ECDSA', hash: 'SHA-512' }; \
         const { privateKey: k, publicKey: p } = await s.generateKey(a, true, ['sign', 'verify']); \
         const g = await s.sign(h, k, data); say(g.byteLength); say(await s.verify(h, p, g, data)); \
         say(await s.verify(h, p, g, text('other'))); \
         for (const hash of ['SHA-1', 'SHA-384']) say(await s.verify({ name: 'ECDSA', hash }, p, \
         await s.sign({ name: 'ECDSA', hash }, k, data), data)); \
         const j = await s.exportKey('jwk', k); say(j.d.length); \
         const again = await s.importKey('pkcs8', await s.exportKey('pkcs8', k), a, true, ['sign']); \
         say((await s.exportKey('jwk', again)).d == j.d); \
         const e = { name: 'ECDH', namedCurve: 'P-521' }; \
         const one = await s.generateKey(e, false, ['deriveBits']); \
         const two = await s.generateKey(e, false, ['deriveBits']); \
         const b1 = await s.deriveBits({ name: 'ECDH', public: two.publicKey }, one.privateKey, 521); \
         const b2 = await s.deriveBits({ name: 'ECDH', public: one.publicKey }, two.privateKey, 521); \
         say(b1.byteLength); say(hex(b1) == hex(b2))";
    assert_eq!(told(script), "132 true false true true 88 true 66 true");
}

#[test]
fn a_page_can_ask_what_works_and_take_the_open_half_of_a_key() {
    let all = told(
        "const pair = await s.generateKey('Ed25519', false, ['sign', 'verify']);
         const open = await s.getPublicKey(pair.privateKey, ['verify']);
         const raw = async k => b(await s.exportKey('raw-public', k));
         say(open.type); say(await raw(open) === await raw(pair.publicKey));
         const can = (...x) => say(SubtleCrypto.supports(...x));
         can('sign', 'Ed25519'); can('encrypt', 'Ed25519'); can('digest', 'SHA-256');
         can('generateKey', { name: 'AES-GCM', length: 256 });
         can('generateKey', { name: 'AES-GCM', length: 100 });",
    );
    assert_eq!(all, "public true true false true true false");
}

#[cfg(feature = "rare-keys")]
#[test]
fn a_page_can_use_the_ways_that_few_ask_for() {
    let all = told(
        "const refused = p => p.then(() => say('taken'), e => say(e.name));
         say(hex(await s.digest('SHA3-256', data)).length);
         say((await s.digest({ name: 'cSHAKE128', outputLength: 24 }, data)).byteLength);
         refused(s.digest({ name: 'cSHAKE128', outputLength: 4294967288 }, data));
         refused(s.importKey('raw', new Uint8Array(16), 'AES-OCB', true, ['encrypt']));
         for (const [name, size] of [['AES-OCB', 15], ['ChaCha20-Poly1305', 12]]) {
             const k = await s.generateKey({ name, length: 128 }, true, ['encrypt', 'decrypt']);
             const iv = new Uint8Array(size), how = { name, iv, additionalData: data };
             const sealed = await s.encrypt(how, k, data);
             say(sealed.byteLength - data.length);
             say(b(await s.decrypt(how, k, sealed)) == b(data));
             await refused(s.decrypt({ name, iv }, k, sealed));
             say((await s.exportKey('jwk', k)).alg);
         }
         const k = await s.generateKey('KMAC256', false, ['sign', 'verify']);
         const how = { name: 'KMAC256', outputLength: 64 }, proof = await s.sign(how, k, data);
         say(k.algorithm.length); say(proof.byteLength); say(await s.verify(how, k, proof, data));
         await refused(s.verify({ ...how, outputLength: 0 }, k, new Uint8Array(0), data));",
    );
    let (head, rest) = all.split_at(all.find(" 16 true").unwrap_or(0));
    let mut head: Vec<_> = head.split(' ').collect();
    head.sort_unstable();
    assert_eq!(head, ["3", "64", "NotSupportedError", "OperationError"]);
    assert_eq!(
        rest,
        " 16 true OperationError A128OCB 16 true OperationError C20P 256 8 true OperationError"
    );
}
