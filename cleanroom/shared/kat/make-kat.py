#!/usr/bin/env python3
# WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#
# make-kat.py - KNOWN ANSWERS for every primitive and encoding tfmd uses that is defined outside tfmd (PROCESS.md "How testing is
# done", item 2; adopted 25 Nov 2026 after PKCE was built with BLAKE2b in place of SHA-256 and passed tests that used the same wrong
# function on both sides).  Every value is COMPUTED here by Python's standard library - never typed from memory (a vector quoted
# from memory was wrong on 25 Nov 2026).  The output, kat.json, is committed; implementers' tests must use its values.
#
#   python3 -I cleanroom/shared/kat/make-kat.py cleanroom/shared/kat/kat.json      (writes the file; with no argument, prints it)
# (In cleanroom/shared/, not verifier/: implementers read it - its values are public facts, not hidden checks.)
# It also makes the recovery-secret vector (recovery-k2-names.md K1-K6) and checks its own rules (every substitution named at its position).
# It checks its own HKDF and TOTP against the RFCs' published answers before writing anything.
#
# Inputs are fixed text, so the file is the same on every run.  Primitives Python's standard library lacks (XChaCha20-Poly1305,
# Argon2id) are made for the sealed kit file (`sealed_kit`, backup stage 6 row 123) from two independent implementations - the
# system `openssl kdf` and a pure-Python construction checked against RFC 8439 - with libsodium through ctypes as a third witness.
# Needs the `openssl` command (3.2+ for ARGON2ID) and libsodium; nothing is downloaded.
import base64, hashlib, hmac, json, struct, sys


def b64url(b):
    return base64.urlsafe_b64encode(b).rstrip(b"=").decode()


def totp(secret, t, digits=6, step=30, algo="sha1"):
    """RFC 6238 TOTP, computed here (the RFC's own test secret and times are used below)."""
    c = struct.pack(">Q", int(t) // step)
    h = hmac.new(secret, c, algo).digest()
    o = h[-1] & 0x0F
    code = (struct.unpack(">I", h[o:o + 4])[0] & 0x7FFFFFFF) % (10 ** digits)
    return str(code).zfill(digits)


inputs = {"empty": b"", "abc": b"abc", "fox": b"The quick brown fox jumps over the lazy dog", "unicode": "Café ✓ 日本".encode()}
out = {"_about": "tfmd known answers, computed by Python's standard library (make-kat.py); hex unless named otherwise",
       "_python": sys.version.split()[0]}

out["sha256"] = {k: hashlib.sha256(v).hexdigest() for k, v in inputs.items()}
out["sha512"] = {k: hashlib.sha512(v).hexdigest() for k, v in inputs.items()}
out["blake2b_256"] = {k: hashlib.blake2b(v, digest_size=32).hexdigest() for k, v in inputs.items()}
out["blake2b_512"] = {k: hashlib.blake2b(v).hexdigest() for k, v in inputs.items()}
out["blake2b_256_keyed"] = {"key": "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
                            **{k: hashlib.blake2b(v, digest_size=32, key=bytes(range(32))).hexdigest() for k, v in inputs.items()}}
hk = b"tfmd-known-answer-key"
out["hmac_sha256"] = {"key_text": hk.decode(), **{k: hmac.new(hk, v, "sha256").hexdigest() for k, v in inputs.items()}}

# base64url without padding (RFC 4648 section 5, as JOSE / PKCE use it) of byte strings that exercise every tail length and both
# characters that differ from standard base64 ('-' and '_')
b64_cases = {"len0": b"", "len1": b"\xfb", "len2": b"\xfb\xff", "len3": b"\xfb\xff\xbf", "len4": b"\xfb\xff\xbf\xfe",
             "abc": b"abc", "hi_bytes": bytes(range(250, 256))}
out["base64url_nopad"] = {k: {"hex": v.hex(), "b64url": b64url(v), "b64_std": base64.b64encode(v).decode()} for k, v in b64_cases.items()}

# PKCE S256 (RFC 7636 4.2): challenge = BASE64URL-NOPAD(SHA-256(ASCII(verifier))) - verifiers holding every unreserved character
verifiers = ["dBjftJeZ4CVP-mJ0dzAtVXVTxmKz5Lb4Rnu8wA0ty7A",
             "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~",
             "a" * 43, "Z" * 128, "0-1.2_3~4" * 5]
out["pkce_s256"] = [{"verifier": v, "challenge": b64url(hashlib.sha256(v.encode()).digest())} for v in verifiers]

# TOTP (RFC 6238) with the RFC's own ASCII secret and times, SHA-1, 8 digits (the RFC's table) and 6 digits (what tfmd shows)
sec = b"12345678901234567890"
times = [59, 1111111109, 1111111111, 1234567890, 2000000000, 20000000000]
out["totp_sha1"] = {"secret_ascii": sec.decode(), "secret_base32": base64.b32encode(sec).decode(),
                    "digits8": {str(t): totp(sec, t, 8) for t in times}, "digits6": {str(t): totp(sec, t, 6) for t in times}}

# HKDF-SHA256 (RFC 5869) - in case a key derivation uses it; computed here
def hkdf(ikm, salt, info, n):
    prk = hmac.new(salt, ikm, "sha256").digest()
    t, okm, i = b"", b"", 1
    while len(okm) < n:
        t = hmac.new(prk, t + info + bytes([i]), "sha256").digest(); okm += t; i += 1
    return okm[:n]
# the inputs of RFC 5869 appendix A.1 (IKM 22 bytes of 0x0b, salt 0x00..0x0c, info 0xf0..0xf9, L 42), so this function is itself
# checked against the RFC's published OKM when the file is made (see the assertion below)
_ikm, _salt, _info = b"\x0b" * 22, bytes(range(13)), bytes(range(0xf0, 0xfa))
_okm = hkdf(_ikm, _salt, _info, 42).hex()
assert _okm.startswith("3cb25f25faacd57a90434f64d0362f2a"), "HKDF does not reproduce RFC 5869 A.1 - this generator is wrong"
out["hkdf_sha256"] = {"ikm_hex": _ikm.hex(), "salt_hex": _salt.hex(), "info_hex": _info.hex(), "okm42": _okm}
# and the TOTP function against RFC 6238's own table (SHA-1, 8 digits)
assert out["totp_sha1"]["digits8"]["59"] == "94287082" and out["totp_sha1"]["digits8"]["1111111109"] == "07081804", \
    "TOTP does not reproduce RFC 6238's table - this generator is wrong"

# The RECOVERY SECRET K2 (recovery-k2-names.md sections 1-2, 7; decided 29 Nov 2026; it REPLACED the 256-bit K1 key vector `recovery_key` of
# backup-stage5-names.md rows 34-41, 70-75): a fixed MADE-UP 15-byte secret, its 23 data characters, the two GF(32) check characters
# (K3), the paper line, and a located error.  Everything is computed here from the rules and re-checked (every substitution named at its
# position, every swap and double error refused).  The LOCK (`recovery_lock`) is made further down, after the AEAD is available.
CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"


def crockford_encode(bits):
    """a string of '0'/'1' characters, most significant bit first, five at a time -> Crockford characters"""
    assert len(bits) % 5 == 0
    return "".join(CROCKFORD[int(bits[i:i + 5], 2)] for i in range(0, len(bits), 5))


def xtime(a):
    """multiplication by x in GF(32), polynomial x^5 + x^2 + 1 (row 70): shift left, and when bit 5 (0x20) comes out, xor 0x25
    (which clears that bit and adds x^2 + 1).  Read on the SHIFTED value: tested on a 5-bit a itself, `a & 0x20` is never true."""
    t = a << 1
    return t ^ 0x25 if t & 0x20 else t


def gf_mul(a, b):
    """GF(32) product, polynomial x^5 + x^2 + 1: shift-and-add using xtime"""
    r = 0
    while b:
        if b & 1:
            r ^= a
        a = xtime(a)
        b >>= 1
    return r


# K3 (recovery-k2-names.md section 1): over all 25 values in order, s0 ^= v; s1 = xtime(s1) ^ v; valid when s0 == 2 and s1 == 2
_LOG = {}
_p = 1
for _i in range(31):
    _LOG[_p] = _i
    _p = xtime(_p)
assert _p == 1 and len(_LOG) == 31, "x is not primitive for x^5 + x^2 + 1"
_EXP = {v: k for k, v in _LOG.items()}


def k3_state(vals):
    s0 = s1 = 0
    for v in vals:
        s0 ^= v
        s1 = xtime(s1) ^ v
    return s0, s1


def k3_check(text25):
    """-> (True, None) when valid; (False, None) for `checksum`; (False, n) for an error located in group n (1..5)"""
    vals = [CROCKFORD.index(c) for c in text25]
    s0, s1 = k3_state(vals)
    if (s0, s1) == (2, 2):
        return True, None
    e0, e1 = s0 ^ 2, s1 ^ 2
    if e0 == 0 or e1 == 0:
        return False, None
    # e1 / e0 = x^(24 - position)  (position 24 is the last character)
    d = (_LOG[e1] - _LOG[e0]) % 31
    pos = 24 - d
    if not 0 <= pos <= 24:
        return False, None
    return False, pos // 5 + 1


def k3_position(text25):
    """the located position (0..24) or None - for the vector"""
    vals = [CROCKFORD.index(c) for c in text25]
    s0, s1 = k3_state(vals)
    e0, e1 = s0 ^ 2, s1 ^ 2
    if e0 == 0 or e1 == 0:
        return None
    pos = 24 - (_LOG[e1] - _LOG[e0]) % 31
    return pos if 0 <= pos <= 24 else None


# a MADE-UP 15-byte secret (never a real one); its top 115 bits, most significant first, 5 at a time -> 23 characters (K1)
_rs = bytes((0x11 + 0x1d * i) % 256 for i in range(15))
_rsbits = format(int.from_bytes(_rs, "big"), "0120b")[:115]
_rdata = crockford_encode(_rsbits)
assert len(_rdata) == 23 and len(_rsbits) == 115
# the two check characters (K3): solve s0 == 2 and s1 == 2 for the last two values (searched, then confirmed unique)
_sol = [(a, b) for a in range(32) for b in range(32) if k3_state([CROCKFORD.index(c) for c in _rdata] + [a, b]) == (2, 2)]
assert len(_sol) == 1, _sol
_rcheck = CROCKFORD[_sol[0][0]] + CROCKFORD[_sol[0][1]]
_rtyped25 = _rdata + _rcheck
_rgroups = [_rtyped25[5 * i:5 * i + 5] for i in range(5)]
_rtyped29 = "-".join(_rgroups)
_rpaper = "TFMD-K2-" + _rtyped29
assert len(_rtyped25) == 25 and len(_rtyped29) == 29 and len(_rpaper) == 37 and k3_check(_rtyped25) == (True, None)


def _alt_check():
    """a second, independent reading of K3: the polynomial value over GF(32) written as sums of powers of x (checks the xtime route)"""
    vals = [CROCKFORD.index(c) for c in _rtyped25]
    s0 = 0
    s1 = 0
    for i, v in enumerate(vals):
        s0 ^= v
        s1 ^= gf_mul(v, _EXP[(24 - i) % 31])
    return s0, s1


assert _alt_check() == (2, 2), "the xtime recurrence and the power-sum disagree"
# every single substitution of the 25 (25 x 31 = 775) is named at its exact position and group; every neighbour swap and every swap of
# two different characters is refused as `checksum`; every double error (25 choose 2 x 31 x 31) is refused
_subs = 0
for _i in range(25):
    for _c in CROCKFORD:
        if _c == _rtyped25[_i]:
            continue
        _s = _rtyped25[:_i] + _c + _rtyped25[_i + 1:]
        _ok, _g = k3_check(_s)
        assert not _ok and _g == _i // 5 + 1 and k3_position(_s) == _i, f"a substitution at {_i} to {_c} is not named at its position"
        _subs += 1
_swaps = _nswaps = 0
for _i in range(25):
    for _j in range(_i + 1, 25):
        if _rtyped25[_i] == _rtyped25[_j]:
            continue
        _t = list(_rtyped25); _t[_i], _t[_j] = _t[_j], _t[_i]
        assert k3_check("".join(_t)) == (False, None), f"a swap of {_i} and {_j} is not refused as checksum"
        _swaps += 1
        _nswaps += (_j == _i + 1)
_doubles = _wrong_group = 0
for _i in range(25):
    for _j in range(_i + 1, 25):
        for _ci in CROCKFORD:
            if _ci == _rtyped25[_i]:
                continue
            for _cj in CROCKFORD:
                if _cj == _rtyped25[_j]:
                    continue
                _t = list(_rtyped25); _t[_i], _t[_j] = _ci, _cj
                _ok, _g = k3_check("".join(_t))
                assert not _ok, f"a double error at {_i}, {_j} is accepted"
                _doubles += 1
                if _g is not None and _g not in (_i // 5 + 1, _j // 5 + 1):
                    _wrong_group += 1
assert _subs == 25 * 31 and _doubles == 300 * 31 * 31
_err_pos = 12
_err_char = "Z" if _rtyped25[_err_pos] != "Z" else "Y"
_err25 = _rtyped25[:_err_pos] + _err_char + _rtyped25[_err_pos + 1:]
assert k3_check(_err25) == (False, _err_pos // 5 + 1)
_swap25 = list(_rtyped25); _swap25[3], _swap25[4] = _swap25[4], _swap25[3]
_swap25 = "".join(_swap25)
assert _rtyped25[3] != _rtyped25[4] and k3_check(_swap25) == (False, None)
out["recovery_secret"] = {
    "_about": "recovery-k2-names.md section 1 (K1-K6); a MADE-UP 15-byte secret (never a real one): its top 115 bits, most significant first, as 23 Crockford characters, "
              "then the two check characters of K3 (GF(32), x^5 + x^2 + 1, the built xtime), grouped 5 x 5, the paper line `TFMD-K2-` + 29 typed characters",
    "secret_hex": _rs.hex(), "bits115": _rsbits, "alphabet": CROCKFORD,
    "data23": _rdata, "check2": _rcheck, "typed25": _rtyped25, "groups": _rgroups, "typed29": _rtyped29,
    "paper": _rpaper, "paper_len": len(_rpaper), "canonical_bytes_hex": _rdata.encode().hex(),
    # 2 Dec 2026, the rename to WebMV (rename-webmv-names.md RN12, clarification (a)): a NEW kit prints `WMV-K2-` + the same 29 typed
    # characters; `paper` above (`TFMD-K2-`) stays - a kit already printed is still accepted.  Additions only: no existing answer moves.
    "paper_wmv": "WMV-K2-" + _rtyped29, "paper_wmv_len": len("WMV-K2-" + _rtyped29),
    "check_rule": "s0 ^= v; s1 = xtime(s1) ^ v over the 25 values in order; valid when s0 == 2 and s1 == 2; e0 = s0 ^ 2, e1 = s1 ^ 2; both non-zero: "
                  "position = 24 - log2(e1 / e0), group = position / 5 + 1 (outside 0..24: checksum); exactly one zero: checksum",
    "located_error": {"position": _err_pos, "group": _err_pos // 5 + 1, "wrong_char": _err_char, "right_char": _rtyped25[_err_pos],
                      "typed25": _err25, "paper": "TFMD-K2-" + "-".join(_err25[5 * i:5 * i + 5] for i in range(5))},
    "swap_refused": {"positions": [3, 4], "typed25": _swap25, "reason": "checksum"},
    "self_check": {"substitutions_tried": _subs, "all_named_at_position": True, "swaps_tried": _swaps, "neighbour_swaps_tried": _nswaps,
                   "all_swaps_refused_as_checksum": True, "double_errors_tried": _doubles, "all_double_errors_refused": True,
                   "double_errors_naming_a_wrong_group": _wrong_group}}

# The SEALED KIT FILE (backup-stage6-names.md rows 20-28, 115-117, 119, 123; added 29 Nov 2026).  Two independent implementations
# and no download: Argon2id from the system `openssl kdf` command line (OpenSSL 3.5), XChaCha20-Poly1305 as a pure-Python
# construction below (checked first against RFC 8439's published ChaCha20 / Poly1305 / AEAD vectors, typed here from the RFC's
# sections 2.3.2, 2.5.2 and 2.8.2); the system libsodium through ctypes is a THIRD witness only (alone it would be the same function
# on both sides).  Every input is made up and public.
import ctypes, ctypes.util, subprocess


def _rotl(v, n):
    return ((v << n) & 0xFFFFFFFF) | (v >> (32 - n))


def _qr(s, a, b, c, d):
    s[a] = (s[a] + s[b]) & 0xFFFFFFFF; s[d] = _rotl(s[d] ^ s[a], 16)
    s[c] = (s[c] + s[d]) & 0xFFFFFFFF; s[b] = _rotl(s[b] ^ s[c], 12)
    s[a] = (s[a] + s[b]) & 0xFFFFFFFF; s[d] = _rotl(s[d] ^ s[a], 8)
    s[c] = (s[c] + s[d]) & 0xFFFFFFFF; s[b] = _rotl(s[b] ^ s[c], 7)


def _rounds(s):
    w = list(s)
    for _ in range(10):
        _qr(w, 0, 4, 8, 12); _qr(w, 1, 5, 9, 13); _qr(w, 2, 6, 10, 14); _qr(w, 3, 7, 11, 15)
        _qr(w, 0, 5, 10, 15); _qr(w, 1, 6, 11, 12); _qr(w, 2, 7, 8, 13); _qr(w, 3, 4, 9, 14)
    return w


_SIGMA = [0x61707865, 0x3320646e, 0x79622d32, 0x6b206574]


def chacha20_block(key, counter, nonce12):
    s = _SIGMA + list(struct.unpack("<8I", key)) + [counter] + list(struct.unpack("<3I", nonce12))
    w = _rounds(s)
    return struct.pack("<16I", *[(w[i] + s[i]) & 0xFFFFFFFF for i in range(16)])


def hchacha20(key, nonce16):
    s = _SIGMA + list(struct.unpack("<8I", key)) + list(struct.unpack("<4I", nonce16))
    w = _rounds(s)
    return struct.pack("<8I", *(w[0:4] + w[12:16]))


def chacha20_xor(key, counter, nonce12, data):
    o = bytearray()
    for i in range(0, len(data), 64):
        blk = chacha20_block(key, counter + i // 64, nonce12)
        o += bytes(a ^ b for a, b in zip(data[i:i + 64], blk))
    return bytes(o)


def poly1305(key, msg):
    r = int.from_bytes(key[:16], "little") & 0x0ffffffc0ffffffc0ffffffc0fffffff
    sk = int.from_bytes(key[16:32], "little")
    p, acc = (1 << 130) - 5, 0
    for i in range(0, len(msg), 16):
        n = int.from_bytes(msg[i:i + 16] + b"\x01", "little")
        acc = ((acc + n) * r) % p
    return ((acc + sk) & ((1 << 128) - 1)).to_bytes(16, "little")


def _pad16(b):
    return b"\x00" * (-len(b) % 16)


def aead_chacha20poly1305(key, nonce12, aad, pt):
    otk = chacha20_block(key, 0, nonce12)[:32]
    ct = chacha20_xor(key, 1, nonce12, pt)
    mac = poly1305(otk, aad + _pad16(aad) + ct + _pad16(ct) + struct.pack("<QQ", len(aad), len(ct)))
    return ct, mac


def xchacha20poly1305(key, nonce24, aad, pt):
    sub = hchacha20(key, nonce24[:16])
    ct, tag = aead_chacha20poly1305(sub, b"\x00" * 4 + nonce24[16:], aad, pt)
    return ct + tag


# RFC 8439 section 2.3.2 (the ChaCha20 block function), 2.5.2 (Poly1305) and 2.8.2 (the AEAD), typed from the RFC
_k = bytes(range(32))
assert chacha20_block(_k, 1, bytes.fromhex("000000090000004a00000000")).hex() == (
    "10f1e7e4d13b5915500fdd1fa32071c4c7d1f4c733c0680304 22aa9ac3d46c4e".replace(" ", "") +
    "d2826446079faa0914c2d705d98b02a2b5129cd1de164eb9cbd083e8a2503c4e"), "ChaCha20 does not reproduce RFC 8439 2.3.2"
assert poly1305(bytes.fromhex("85d6be7857556d337f4452fe42d506a80103808afb0db2fd4abff6af4149f51b"),
                b"Cryptographic Forum Research Group").hex() == "a8061dc1305136c6c22b8baf0c0127a9", "Poly1305 does not reproduce RFC 8439 2.5.2"
_rfc_pt = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it."
_rfc_ct, _rfc_tag = aead_chacha20poly1305(bytes(range(0x80, 0xa0)), bytes.fromhex("070000004041424344454647"),
                                          bytes.fromhex("50515253c0c1c2c3c4c5c6c7"), _rfc_pt)
assert _rfc_ct.hex() == ("d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d63dbea45e8ca9671282fafb69da92728b"
                         "1a71de0a9e060b2905d6a5b67ecd3b3692ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc"
                         "3ff4def08e4b7a9de576d26586cec64b6116") and _rfc_tag.hex() == "1ae10b594f09e26a7e902ecbd0600691", \
    "ChaCha20-Poly1305 does not reproduce RFC 8439 2.8.2"

LOCK_SALT = bytes(range(0x80, 0x90))                     # recovery-k2-names.md section 2 (made up)
LOCK_NONCE = bytes(range(0xc0, 0xd8))
LOCK_OPS, LOCK_MEM = 3, 67108864                         # frozen: 3, 64 MiB
LOCK_MASTER = bytes(range(0x00, 0x20))                   # made up (the same bytes as master m0)
LOCK_KITNO, LOCK_MGEN = 1, 1


def argon2id_openssl(password, salt, ops, mem_bytes):
    r = subprocess.run(["openssl", "kdf", "-keylen", "32", "-kdfopt", "hexpass:" + password.hex(),
                        "-kdfopt", "hexsalt:" + salt.hex(), "-kdfopt", f"iter:{ops}", "-kdfopt", f"memcost:{mem_bytes // 1024}",
                        "-kdfopt", "lanes:1", "-kdfopt", "threads:1", "-kdfopt", "version:19", "ARGON2ID"],
                       capture_output=True, text=True, check=True, timeout=120, env={"PATH": "/usr/bin:/bin"})
    k = bytes.fromhex(r.stdout.strip().replace(":", ""))
    assert len(k) == 32
    return k


# K = Argon2id(the 23 data characters, the salt, 3, 64 MiB, p=1); kit id = keyed_hash(K, ...)[..4] - keyed_hash is BLAKE2b, digest 32,
# keyed by K (tfmd/crypto/src/lib.rs `keyed_hash`, read 29 Nov 2026)
LOCK_K = argon2id_openssl(out["recovery_secret"]["data23"].encode(), LOCK_SALT, LOCK_OPS, LOCK_MEM)
LOCK_KITID = hashlib.blake2b(b"tfmd recovery kit id v1", key=LOCK_K, digest_size=32).digest()[:4]
LOCK_AEADKEY = hashlib.blake2b(b"tfmd recovery lock key v1", key=LOCK_K, digest_size=32).digest()

SEAL_PASS = "correct horse battery staple tfmd"          # made up and public (>= 15 characters, row 6)
SEAL_SALT = bytes(range(0x40, 0x50))                     # 16 bytes
SEAL_NONCE = bytes(range(0x60, 0x78))                    # 24 bytes
SEAL_OPS, SEAL_MEM = 3, 268435456                        # rows 22-23 / 116-117
_kitkey = out["recovery_secret"]["paper"]
_plain = ("tfmd recovery kit (known-answer test file)\n" + _kitkey + "\n").encode()
_header = (b"TFMD-KF1" + b"\x01" + struct.pack(">II", SEAL_OPS, SEAL_MEM) + SEAL_SALT + b"\x01" + SEAL_NONCE)
assert len(_header) == 58

# (a) Argon2id: the system `openssl kdf`, argument list (never a shell string), passphrase and salt as hex
_ossl = subprocess.run(["openssl", "kdf", "-keylen", "32", "-kdfopt", "hexpass:" + SEAL_PASS.encode().hex(),
                        "-kdfopt", "hexsalt:" + SEAL_SALT.hex(), "-kdfopt", f"iter:{SEAL_OPS}", "-kdfopt", f"memcost:{SEAL_MEM // 1024}",
                        "-kdfopt", "lanes:1", "-kdfopt", "threads:1", "-kdfopt", "version:19", "ARGON2ID"],
                       capture_output=True, text=True, check=True, timeout=120, env={"PATH": "/usr/bin:/bin"})
_key_a = bytes.fromhex(_ossl.stdout.strip().replace(":", ""))
assert len(_key_a) == 32
# (b) XChaCha20-Poly1305, pure Python (header = associated data, row 27)
_ct_b = xchacha20poly1305(_key_a, SEAL_NONCE, _header, _plain)
_file = _header + _ct_b
assert len(_file) == 58 + len(_plain) + 16
# (c) the third witness: the system libsodium through ctypes
_sod = ctypes.CDLL(ctypes.util.find_library("sodium") or "libsodium.so.23")
assert _sod.sodium_init() >= 0
_kc = ctypes.create_string_buffer(32)
_pw = SEAL_PASS.encode()
assert _sod.crypto_pwhash(_kc, ctypes.c_ulonglong(32), _pw, ctypes.c_ulonglong(len(_pw)), SEAL_SALT, ctypes.c_ulonglong(SEAL_OPS),
                          ctypes.c_size_t(SEAL_MEM), ctypes.c_int(2)) == 0, "libsodium crypto_pwhash failed"
assert _sod.crypto_pwhash_alg_argon2id13() == 2
assert _kc.raw == _key_a, "OpenSSL's Argon2id and libsodium's disagree"
_cc = ctypes.create_string_buffer(len(_plain) + 16)
_cl = ctypes.c_ulonglong(0)
assert _sod.crypto_aead_xchacha20poly1305_ietf_encrypt(_cc, ctypes.byref(_cl), _plain, ctypes.c_ulonglong(len(_plain)), _header,
                                                       ctypes.c_ulonglong(len(_header)), None, SEAL_NONCE, _kc) == 0
assert _cc.raw[:_cl.value] == _ct_b, "the pure-Python XChaCha20-Poly1305 and libsodium's disagree"
# HChaCha20 against libsodium's own too
_hc = ctypes.create_string_buffer(32)
assert _sod.crypto_core_hchacha20(_hc, SEAL_NONCE[:16], _key_a, None) == 0 and _hc.raw == hchacha20(_key_a, SEAL_NONCE[:16])
out["sealed_kit"] = {
    "_about": "backup-stage6-names.md rows 20-28, 115-117, 119, 123; MADE-UP passphrase, salt, nonce; key by system openssl kdf ARGON2ID, "
              "XChaCha20-Poly1305 by a pure-Python construction (checked against RFC 8439 2.3.2, 2.5.2, 2.8.2); libsodium via ctypes "
              "agrees (third witness). The plaintext is a minimal kit text: a title line, the key line, a final LF (only the TFMD-K2- line counts, K23)",
    "passphrase": SEAL_PASS, "passphrase_hex": _pw.hex(), "salt_hex": SEAL_SALT.hex(), "nonce_hex": SEAL_NONCE.hex(),
    "ops": SEAL_OPS, "memory_bytes": SEAL_MEM, "memory_kib": SEAL_MEM // 1024, "argon2_version": 19, "parallelism": 1,
    "plaintext": _plain.decode(), "plaintext_hex": _plain.hex(), "plaintext_len": len(_plain),
    "recovery_secret_printed": _kitkey, "kit_id": LOCK_KITID.hex().upper(),
    "header_hex": _header.hex(), "header_len": len(_header), "derived_key_hex": _key_a.hex(),
    "ciphertext_and_tag_hex": _ct_b.hex(), "tag_hex": _ct_b[-16:].hex(),
    "file_hex": _file.hex(), "file_len": len(_file),
    "witnesses": {"argon2id": "openssl kdf == libsodium crypto_pwhash(ALG_ARGON2ID13)", "xchacha20poly1305": "pure Python == libsodium crypto_aead_xchacha20poly1305_ietf_encrypt",
                  "rfc8439_self_checks": ["2.3.2 ChaCha20 block", "2.5.2 Poly1305", "2.8.2 ChaCha20-Poly1305 AEAD"], "hchacha20": "pure Python == libsodium crypto_core_hchacha20"}}

# MASTER-KEY ROTATION, step R1 (key-rotation-names.md rows 40, 41, section 3b, section 9; added 29 Nov 2026).  The FINGERPRINT (row 40) and
# the KEY FILE VERSION 2 as built (tfmd/db/src/keyfile.rs `fingerprint`, `seal_key`, `KeyFile::header` / `body` / `encode`, read 29 Nov 2026
# by the verifier): the layout is tfmd's own, so what is independent here is the construction (keyed BLAKE2b, XChaCha20-Poly1305), not the
# layout.  Every key and id below is MADE UP and public.  The build seals with a RANDOM nonce (`crypto::seal` = nonce || ciphertext || tag);
# a fixed nonce is used here so the file is the same on every run - the reader takes the first 24 bytes of the sealed part as the nonce, so a
# file made here opens in the build and the other way round.
def _kfp(master):
    """row 40: keyed BLAKE2b, digest 32, key = the 32-byte master, message = the ASCII text; -> the 32 bytes"""
    return hashlib.blake2b(b"tfmd master key fingerprint v1", key=master, digest_size=32).digest()


_masters = {"m0": bytes(range(0x00, 0x20)), "m1": bytes(range(0x20, 0x40)), "m2": bytes(range(0xa0, 0xc0))}
out["master_fingerprint"] = {
    "_about": "key-rotation-names.md row 40; keyed BLAKE2b (digest 32, key = the 32-byte master) over the ASCII bytes `tfmd master key fingerprint v1`; "
              "the key file keeps the first 16 bytes, the manifests the first 4 as 8 lower-case hex, the kit / key status / answers 8 UPPER-case hex; "
              "the generation is not part of it.  MADE-UP masters: m0 = bytes 0x00..0x1f (the recovery-key vector's), m1 = 0x20..0x3f, m2 = 0xa0..0xbf",
    "message": "tfmd master key fingerprint v1",
    **{k: {"master_hex": v.hex(), "digest32_hex": _kfp(v).hex(), "key_file_hex": _kfp(v)[:16].hex(),
           "text_lower": _kfp(v)[:4].hex(), "text_upper": _kfp(v)[:4].hex().upper()} for k, v in _masters.items()}}
assert len({_kfp(v)[:4] for v in _masters.values()}) == 3
# libsodium's own keyed BLAKE2b (crypto_generichash) is the third witness for the fingerprint
for _k, _v in _masters.items():
    _gh = ctypes.create_string_buffer(32)
    assert _sod.crypto_generichash(_gh, ctypes.c_size_t(32), b"tfmd master key fingerprint v1", ctypes.c_ulonglong(30), _v, ctypes.c_size_t(32)) == 0
    assert _gh.raw == _kfp(_v), "hashlib's keyed BLAKE2b and libsodium's disagree"


def _kslot(gen, tag):
    return struct.pack(">I", gen) + bytes((tag + i) % 256 for i in range(32))


def _kslots(cur, nxt=None, kept=()):
    b = _kslot(*cur)
    b += (b"\x01" + _kslot(*nxt)) if nxt else b"\x00"
    b += struct.pack(">I", len(kept))
    for k in kept:
        b += _kslot(*k)
    return b


def _kfile(name, mgen, master, db_id, dbk, fr, system=None, nonce=None):
    nb = name.encode()
    header = b"TFMDKEY\x02" + struct.pack(">H", len(nb)) + nb + struct.pack(">I", mgen) + _kfp(master)[:16]
    body = db_id.encode() + dbk + fr + ((b"\x01" + system) if system is not None else b"\x00")
    seal_key = hashlib.blake2b(b"tfmd key file v2 seal", key=master, digest_size=32).digest()
    sealed = nonce + xchacha20poly1305(seal_key, nonce, header, body)
    f = header + sealed
    # third witness: libsodium opens what the pure-Python construction sealed (header = associated data)
    _o = ctypes.create_string_buffer(len(body) + 16)
    _ol = ctypes.c_ulonglong(0)
    assert _sod.crypto_aead_xchacha20poly1305_ietf_decrypt(_o, ctypes.byref(_ol), None, sealed[24:], ctypes.c_ulonglong(len(sealed) - 24),
                                                           header, ctypes.c_ulonglong(len(header)), nonce, seal_key) == 0, "libsodium does not open the key file"
    assert _o.raw[:_ol.value] == body
    return {"name": name, "master_gen": mgen, "master": next(k for k, v in _masters.items() if v == master),
            "db_id": db_id, "header_hex": header.hex(), "header_len": len(header), "seal_key_hex": seal_key.hex(),
            "nonce_hex": nonce.hex(), "body_hex": body.hex(), "body_len": len(body), "file_hex": f.hex(), "file_len": len(f)}


_dbid = "0123456789abcdef0123456789abcdef"
_dk1, _fr1 = _kslots((1, 0x40)), _kslots((1, 0x60))
_sys1 = _kslots((1, 0x80)) + _kslots((1, 0x90)) + _kslots((1, 0xa0))
out["key_file_v2"] = {
    "_about": "key-rotation-names.md row 41 and section 3b; tfmd/db/src/keyfile.rs as built (29 Nov 2026): the clear header `TFMDKEY\\x02` | name length u16 BE | name | "
              "master_gen u32 BE | the 16-byte fingerprint (row 40), then the body sealed with XChaCha20-Poly1305 under the seal key = keyed BLAKE2b-32(master, "
              "`tfmd key file v2 seal`), the header as associated data, the sealed part = a 24-byte nonce || ciphertext || 16-byte tag.  The body = db_id (32 ASCII hex) | "
              "the db_key slot list | the field_root slot list | a flag byte 0, or 1 and the token, totp and ai slot lists (the system database's file); a slot list = "
              "current slot (gen u32 BE + 32 key bytes) | flag 0, or 1 and a next slot | u32 BE count | the kept slots; the decoder refuses more than 1,024 kept and any trailing byte.  "
              "The key bytes are MADE UP (slot key byte i = tag + i).  The cases: `plain_m1` generation 1 under master m1; `rewrapped_m2` the SAME keys re-sealed under m2 as master "
              "generation 2 (what a routine rotation, R1, does to every key file: only the header's master_gen and fingerprint and the seal change, every slot byte is the same); "
              "`next_kept_m2` the slot lists after a database-key rotation (current gen 3, next gen 4, kept 1 and 2; field root current 2, kept 1); `system_m2` the system "
              "database's file with the three system slot lists.  Not built yet and not here: any `kept`-slot rule of R2 (section 9: `db_key.kept` empty after any finish).",
    "layout": {"magic_hex": b"TFMDKEY\x02".hex(), "nonce_len": 24, "tag_len": 16, "max_kept": 1024},
    "slots": {"db_key_gen1_tag": 0x40, "field_root_gen1_tag": 0x60, "token_tag": 0x80, "totp_tag": 0x90, "ai_tag": 0xa0,
              "slot_key_byte_i": "(tag + i) mod 256 for i in 0..31"},
    "plain_m1": _kfile("main", 1, _masters["m1"], _dbid, _dk1, _fr1, nonce=bytes(range(0x10, 0x28))),
    "rewrapped_m2": _kfile("main", 2, _masters["m2"], _dbid, _dk1, _fr1, nonce=bytes(range(0x30, 0x48))),
    "next_kept_m2": _kfile("main", 2, _masters["m2"], _dbid, _kslots((3, 0x44), (4, 0x48), [(1, 0x40), (2, 0x42)]), _kslots((2, 0x64), None, [(1, 0x60)]),
                           nonce=bytes(range(0x50, 0x68))),
    "system_m2": _kfile("system", 2, _masters["m2"], "fedcba9876543210fedcba9876543210", _dk1, _fr1, system=_sys1, nonce=bytes(range(0x70, 0x88))),
}
# the two files of the same keys differ only in header generation / fingerprint and the seal
assert out["key_file_v2"]["plain_m1"]["body_hex"] == out["key_file_v2"]["rewrapped_m2"]["body_hex"]
assert out["key_file_v2"]["plain_m1"]["header_hex"] != out["key_file_v2"]["rewrapped_m2"]["header_hex"]

# The RECOVERY LOCK (recovery-k2-names.md section 2, K7-K10): 134 bytes = an 86-byte header (the associated data) + the 32-byte master
# sealed under XChaCha20-Poly1305 (48 bytes with the tag).  The AEAD key is keyed_hash(K, "tfmd recovery lock key v1").
_fpm = _kfp(LOCK_MASTER)[:16]
_lhead = (b"TFMD-RL1" + b"\x01" + struct.pack(">II", LOCK_OPS, LOCK_MEM) + LOCK_SALT + LOCK_KITID +
          struct.pack(">II", LOCK_KITNO, LOCK_MGEN) + _fpm + b"\x01" + LOCK_NONCE)
assert len(_lhead) == 86
_lct = xchacha20poly1305(LOCK_AEADKEY, LOCK_NONCE, _lhead, LOCK_MASTER)
_lock = _lhead + _lct
assert len(_lct) == 48 and len(_lock) == 134
# third witness: libsodium opens the lock with the key from keyed BLAKE2b (crypto_generichash) and recovers the master
_gk = ctypes.create_string_buffer(32)
assert _sod.crypto_generichash(_gk, ctypes.c_size_t(32), b"tfmd recovery lock key v1", ctypes.c_ulonglong(25), LOCK_K, ctypes.c_size_t(32)) == 0
assert _gk.raw == LOCK_AEADKEY, "hashlib's keyed BLAKE2b and libsodium's disagree on the lock key"
_gi = ctypes.create_string_buffer(32)
assert _sod.crypto_generichash(_gi, ctypes.c_size_t(32), b"tfmd recovery kit id v1", ctypes.c_ulonglong(23), LOCK_K, ctypes.c_size_t(32)) == 0
assert _gi.raw[:4] == LOCK_KITID
_lo = ctypes.create_string_buffer(32)
_lol = ctypes.c_ulonglong(0)
assert _sod.crypto_aead_xchacha20poly1305_ietf_decrypt(_lo, ctypes.byref(_lol), None, _lock[86:], ctypes.c_ulonglong(48),
                                                       _lock[:86], ctypes.c_ulonglong(86), LOCK_NONCE, _gk) == 0, "libsodium does not open the lock"
assert _lo.raw[:_lol.value] == LOCK_MASTER
# libsodium's Argon2id agrees with openssl's for K (the secret's 23 characters as the password)
_kc2 = ctypes.create_string_buffer(32)
_pw2 = out["recovery_secret"]["data23"].encode()
assert _sod.crypto_pwhash(_kc2, ctypes.c_ulonglong(32), _pw2, ctypes.c_ulonglong(len(_pw2)), LOCK_SALT, ctypes.c_ulonglong(LOCK_OPS),
                          ctypes.c_size_t(LOCK_MEM), ctypes.c_int(2)) == 0 and _kc2.raw == LOCK_K, "OpenSSL's Argon2id and libsodium's disagree for the lock"
# a flipped bit anywhere in the lock is refused by libsodium (the 134 bytes are all covered: header as AAD, body by the tag)
_lflip = 0
for _i in range(86, 134):
    _bad = bytearray(_lock); _bad[_i] ^= 1
    assert _sod.crypto_aead_xchacha20poly1305_ietf_decrypt(_lo, ctypes.byref(_lol), None, bytes(_bad[86:]), ctypes.c_ulonglong(48),
                                                           bytes(_bad[:86]), ctypes.c_ulonglong(86), LOCK_NONCE, _gk) != 0
    _lflip += 1
for _i in range(0, 62):
    _bad = bytearray(_lock); _bad[_i] ^= 1
    assert _sod.crypto_aead_xchacha20poly1305_ietf_decrypt(_lo, ctypes.byref(_lol), None, bytes(_bad[86:]), ctypes.c_ulonglong(48),
                                                           bytes(_bad[:86]), ctypes.c_ulonglong(86), LOCK_NONCE, _gk) != 0
    _lflip += 1
out["recovery_lock"] = {
    "_about": "recovery-k2-names.md section 2 (K7-K10) and section 7; MADE-UP secret (the `recovery_secret` vector's 23 data characters), salt, nonce and master "
              "(bytes 0x00..0x1f, the vector m0); K = Argon2id 1.3 (3 passes, 64 MiB, parallelism 1, 32 bytes) by the system openssl kdf, libsodium crypto_pwhash agrees; "
              "kit id = keyed BLAKE2b-32(K, `tfmd recovery kit id v1`)[..4]; AEAD key = keyed BLAKE2b-32(K, `tfmd recovery lock key v1`); the lock by a pure-Python "
              "XChaCha20-Poly1305 (the 86 header bytes are the associated data), opened by libsodium (third witness).  Layout: 0 `TFMD-RL1` | 8 kdf id 01 | 9 ops u32 BE | "
              "13 memory u32 BE | 17 salt 16 | 33 kit id 4 | 37 kit_no u32 BE | 41 master_gen u32 BE | 45 master fingerprint 16 | 61 aead id 01 | 62 nonce 24 | 86 ciphertext 32 + tag 16",
    "secret_data23": out["recovery_secret"]["data23"], "password_hex": _pw2.hex(), "salt_hex": LOCK_SALT.hex(), "ops": LOCK_OPS, "memory_bytes": LOCK_MEM,
    "memory_kib": LOCK_MEM // 1024, "argon2_version": 19, "parallelism": 1, "kdf_output_K_hex": LOCK_K.hex(),
    "kit_id_hex_lower": LOCK_KITID.hex(), "kit_id": LOCK_KITID.hex().upper(), "kit_no": LOCK_KITNO, "master_gen": LOCK_MGEN,
    "master_hex": LOCK_MASTER.hex(), "master_fingerprint_hex": _fpm.hex(), "aead_key_hex": LOCK_AEADKEY.hex(), "nonce_hex": LOCK_NONCE.hex(),
    "header_hex": _lhead.hex(), "header_len": len(_lhead), "ciphertext_and_tag_hex": _lct.hex(), "tag_hex": _lct[-16:].hex(),
    "lock_hex": _lock.hex(), "lock_len": len(_lock), "lock_b64url": b64url(_lock),
    "witnesses": {"argon2id": "openssl kdf == libsodium crypto_pwhash(ALG_ARGON2ID13)", "keyed_blake2b": "hashlib == libsodium crypto_generichash",
                  "xchacha20poly1305": "pure Python seals, libsodium opens", "tampering": f"{_lflip} single-bit flips of the lock refused by libsodium"}}

# Added 30 Nov 2026 (recovery-k2-names.md K19, section 5; R1's checks): the lock a ROUTINE rotation writes - the SAME secret, salt and K (so the same
# kit id and kit_no), the master replaced by m2 (`master_fingerprint`; its fingerprint, master_gen 2) and a fresh (here fixed) nonce.  Made the way
# `recovery_lock` is: header 86 bytes as associated data, pure-Python XChaCha20-Poly1305, Argon2id (K) from `openssl kdf`, libsodium as the witness.
ROT_MASTER, ROT_MGEN, ROT_NONCE = _masters["m2"], 2, bytes(range(0xe0, 0xf8))
_fpr = _kfp(ROT_MASTER)[:16]
_rhead = (b"TFMD-RL1" + b"\x01" + struct.pack(">II", LOCK_OPS, LOCK_MEM) + LOCK_SALT + LOCK_KITID +
          struct.pack(">II", LOCK_KITNO, ROT_MGEN) + _fpr + b"\x01" + ROT_NONCE)
assert len(_rhead) == 86
_rct = xchacha20poly1305(LOCK_AEADKEY, ROT_NONCE, _rhead, ROT_MASTER)
_rlock = _rhead + _rct
assert len(_rct) == 48 and len(_rlock) == 134 and _rlock != _lock and _rlock[17:41] == _lock[17:41]
assert _sod.crypto_aead_xchacha20poly1305_ietf_decrypt(_lo, ctypes.byref(_lol), None, _rlock[86:], ctypes.c_ulonglong(48),
                                                       _rlock[:86], ctypes.c_ulonglong(86), ROT_NONCE, _gk) == 0, "libsodium does not open the rotated lock"
assert _lo.raw[:_lol.value] == ROT_MASTER
_rflip = 0
for _i in list(range(0, 62)) + list(range(86, 134)):
    _bad = bytearray(_rlock); _bad[_i] ^= 1
    assert _sod.crypto_aead_xchacha20poly1305_ietf_decrypt(_lo, ctypes.byref(_lol), None, bytes(_bad[86:]), ctypes.c_ulonglong(48),
                                                           bytes(_bad[:86]), ctypes.c_ulonglong(86), ROT_NONCE, _gk) != 0
    _rflip += 1
out["recovery_lock_rotated"] = {
    "_about": "recovery-k2-names.md K19 (a routine rotation keeps the kit and re-seals the new master under the stored K); the `recovery_lock` vector's secret, salt, ops, "
              "memory, K, kit id, kit_no and AEAD key UNCHANGED; the master is m2 (`master_fingerprint`.m2, bytes 0xa0..0xbf), master_gen 2, the fingerprint field m2's, a fresh "
              "fixed nonce; the layout and the associated data (the 86 header bytes) as `recovery_lock`; Argon2id by openssl kdf, the lock by pure-Python XChaCha20-Poly1305, "
              "libsodium opens it (third witness)",
    "secret_data23": out["recovery_secret"]["data23"], "salt_hex": LOCK_SALT.hex(), "kit_id": LOCK_KITID.hex().upper(), "kit_no": LOCK_KITNO, "master_gen": ROT_MGEN,
    "master_hex": ROT_MASTER.hex(), "master_fingerprint_hex": _fpr.hex(), "aead_key_hex": LOCK_AEADKEY.hex(), "nonce_hex": ROT_NONCE.hex(),
    "header_hex": _rhead.hex(), "header_len": len(_rhead), "ciphertext_and_tag_hex": _rct.hex(), "tag_hex": _rct[-16:].hex(),
    "lock_hex": _rlock.hex(), "lock_len": len(_rlock), "lock_b64url": b64url(_rlock),
    "witnesses": {"argon2id": "the same K as `recovery_lock`", "xchacha20poly1305": "pure Python seals, libsodium opens", "tampering": f"{_rflip} single-bit flips refused by libsodium"}}

# --- rotation R2 (key-rotation-names.md sections 14-15, decided 1 Dec 2026): e3 values, generation-2 blind entries, the G form of
# TOTP / provider rows.  Every key, id and nonce below is made up; each sealed value is made by the pure-Python XChaCha20-Poly1305
# above and OPENED by libsodium (the second witness); keyed BLAKE2b by hashlib.
def _kh(key, msg):
    return hashlib.blake2b(msg, key=key, digest_size=32).digest()


def _sod_open(key, nonce24, ad, ct):
    buf = ctypes.create_string_buffer(len(ct))
    n = ctypes.c_ulonglong(0)
    kb = ctypes.create_string_buffer(key, 32)
    rc = _sod.crypto_aead_xchacha20poly1305_ietf_decrypt(buf, ctypes.byref(n), None, ct, ctypes.c_ulonglong(len(ct)), ad,
                                                         ctypes.c_ulonglong(len(ad)), nonce24, kb)
    return buf.raw[:n.value] if rc == 0 else None


def _u32(n):
    return n.to_bytes(4, "big")


R2_ROOT1 = bytes(range(0x40, 0x60))            # field root, generation 1
R2_ROOT2 = bytes(range(0x60, 0x80))            # field root, generation 2 (after an after-theft)
R2_DBID = "0123456789abcdef0123456789abcdef"
R2_FILEID = "fedcba9876543210fedcba9876543210"
R2_FID = 7                                      # the KEY fid (FileRow::key_fid), decimal in the label, u32 BE in the AD
R2_RID = "O1001"
R2_PLAIN = "Ada Lovelace".encode()
R2_NONCE_V = bytes(range(0xc0, 0xd8))           # 24 bytes, the value's nonce (a real re-seal uses a fresh random one)


def _fkey(root):
    return _kh(root, f"tfmd field key v2\0{R2_DBID}\0{R2_FILEID}\0{R2_FID}".encode())


def _ad_tail():
    return _u32(len(R2_FILEID)) + R2_FILEID.encode() + _u32(R2_FID) + _u32(len(R2_RID)) + R2_RID.encode()


_fk1, _fk2 = _fkey(R2_ROOT1), _fkey(R2_ROOT2)
_ad2 = b"e2" + _ad_tail()
_ad3 = b"e3" + _u32(2) + _ad_tail()
_ct2 = xchacha20poly1305(_fk1, R2_NONCE_V, _ad2, R2_PLAIN)
_ct3 = xchacha20poly1305(_fk2, R2_NONCE_V, _ad3, R2_PLAIN)
assert _sod_open(_fk1, R2_NONCE_V, _ad2, _ct2) == R2_PLAIN, "libsodium does not open the e2 value"
assert _sod_open(_fk2, R2_NONCE_V, _ad3, _ct3) == R2_PLAIN, "libsodium does not open the e3 value"
assert _sod_open(_fk1, R2_NONCE_V, _ad3, _ct3) is None and _sod_open(_fk2, R2_NONCE_V, _ad2, _ct3) is None
_e2 = b"\x01e2:" + b64url(R2_NONCE_V + _ct2).encode()
_e3 = b"\x01e3:2:" + b64url(R2_NONCE_V + _ct3).encode()
out["r2_values"] = {
    "_about": "key-rotation-names.md 14-15 item 1: one plaintext sealed as e2 (field root generation 1) and as e3 (generation 2); the field key = keyed BLAKE2b(root, "
              "'tfmd field key v2\\0' DBID '\\0' FILEID '\\0' FID) with FID the KEY fid in decimal; AD e2 = 'e2' || u32 len(file_id) || file_id || u32 fid || u32 len(record_id) || "
              "record_id; AD e3 = 'e3' || u32 G || the same tail; the text = '\\x01e2:' or '\\x01e3:' G ':' + base64url(nonce || ciphertext || tag), unpadded.  Sealed by pure "
              "Python, opened by libsodium; each key refuses the other's AD.",
    "root_g1_hex": R2_ROOT1.hex(), "root_g2_hex": R2_ROOT2.hex(), "db_id": R2_DBID, "file_id": R2_FILEID, "key_fid": R2_FID, "record_id": R2_RID,
    "plaintext": R2_PLAIN.decode(), "nonce_hex": R2_NONCE_V.hex(), "field_key_g1_hex": _fk1.hex(), "field_key_g2_hex": _fk2.hex(),
    "ad_e2_hex": _ad2.hex(), "ad_e3_hex": _ad3.hex(), "e2_text": _e2.decode("latin-1"), "e3_text": _e3.decode("latin-1"),
    "e2_hex": _e2.hex(), "e3_hex": _e3.hex()}

R2_TYPED_KEY = b"\x02Ada Lovelace"              # stands for the type's key bytes (`ty.key_n`): opaque here, the same input both generations
_bk1 = _kh(_fk1, b"tfmd blind index v1")
_bk2 = _kh(_fk2, b"tfmd blind index v1")
_h1 = _kh(_bk1, b"\x01" + R2_TYPED_KEY)
_h2 = _kh(_bk2, b"\x01" + R2_TYPED_KEY)
out["r2_blind_entries"] = {
    "_about": "key-rotation-names.md 15 item 2: the blind hash key = keyed BLAKE2b(field key, 'tfmd blind index v1'); H = keyed BLAKE2b(hash key, 0x01 || typed_key); "
              "generation 1's entry = [3] || H (as built); generation G >= 2 = [4] || u32 BE G || H_G; the same typed key and ids as r2_values",
    "typed_key_hex": R2_TYPED_KEY.hex(), "blind_key_g1_hex": _bk1.hex(), "blind_key_g2_hex": _bk2.hex(),
    "entry_g1_hex": (b"\x03" + _h1).hex(), "entry_g2_hex": (b"\x04" + _u32(2) + _h2).hex()}

R2_TOTP_KEY = bytes(range(0x80, 0xa0))
R2_AI_KEY = bytes(range(0xa0, 0xc0))
R2_NONCE_T = bytes(range(0xd8, 0xf0))
_tsec = b"JBSWY3DPEHPK3PXP"
_tad = b"ada" + _u32(2)
_tct = xchacha20poly1305(R2_TOTP_KEY, R2_NONCE_T, _tad, _tsec)
assert _sod_open(R2_TOTP_KEY, R2_NONCE_T, _tad, _tct) == _tsec and _sod_open(R2_TOTP_KEY, R2_NONCE_T, b"ada", _tct) is None
_pkey = b"sk-made-up-provider-key-0001"
_pad = b"deepseek" + _u32(2)
_pct = xchacha20poly1305(R2_AI_KEY, R2_NONCE_T, _pad, _pkey)
assert _sod_open(R2_AI_KEY, R2_NONCE_T, _pad, _pct) == _pkey
out["r2_system_rows"] = {
    "_about": "key-rotation-names.md 15 D6: a TOTP secret / provider key of system-key generation G >= 2 is stored as G ':' + base64url(nonce || ciphertext || tag), the "
              "associated data the user name (provider name) then u32 BE G; generation 1 has no prefix and the bare name as AD (as built).  Made-up keys and secrets; "
              "sealed by pure Python, opened by libsodium; the G-less AD refuses the G = 2 value.",
    "totp_key_hex": R2_TOTP_KEY.hex(), "ai_key_hex": R2_AI_KEY.hex(), "nonce_hex": R2_NONCE_T.hex(),
    "totp": {"user": "ada", "secret": _tsec.decode(), "ad_hex": _tad.hex(), "stored": "2:" + b64url(R2_NONCE_T + _tct)},
    "provider": {"name": "deepseek", "key": _pkey.decode(), "ad_hex": _pad.hex(), "stored": "2:" + b64url(R2_NONCE_T + _pct)}}

out["r2_intent"] = {
    "_about": "key-rotation-names.md 15 item 4: NAME.rotate.intent, UTF-8 JSON, one object, LF-terminated, these members in this order (made-up values); `state` "
              "`building` or `swapping`; no key, no path",
    "text": json.dumps({"kind": "rotate.intent/1", "db": "main", "db_id": R2_DBID, "state": "swapping", "db_key_from": 1, "db_key_to": 2,
                        "db_key_id_from": "00112233445566ff", "db_key_id_to": "8899aabbccddeeff", "field_root_from": 1, "field_root_to": 2,
                        "archive_seq": 42, "archive_hash": "ab" * 32, "audit_head": "cd" * 32}) + "\n"}

text = json.dumps(out, indent=1, ensure_ascii=False) + "\n"
if len(sys.argv) > 1:                    # python3 -I make-kat.py cleanroom/shared/kat/kat.json  - writes the committed file
    with open(sys.argv[1], "w", encoding="utf-8") as f:
        f.write(text)
    print(f"make-kat: wrote {sys.argv[1]} ({len(text)} bytes; the RFC 5869 and RFC 6238 self-checks passed)")
else:
    sys.stdout.write(text)
