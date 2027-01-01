import CryptoTokenKit

/// Bind only to cards that implement the YubiKey PIV serial number command.
final class TokenDriver: TKSmartCardTokenDriver, TKSmartCardTokenDriverDelegate {
  func tokenDriver(_ driver: TKSmartCardTokenDriver, createTokenFor card: TKSmartCard, aid: Data?)
    throws -> TKSmartCardToken
  {
    guard PIVAccess.enabled else { throw TKError(.tokenNotFound) }
    let (status, bytes) = try card.send(ins: 0xf8, p1: 0, p2: 0, data: nil, le: 0)
    guard status == 0x9000, bytes.count == 4 else { throw TKError(.tokenNotFound) }
    let serial = bytes.reduce(UInt32(0)) { ($0 << 8) | UInt32($1) }
    let token = Token(smartCard: card, aid: aid, instanceID: String(serial), tokenDriver: self)
    var keys = [TKTokenKeychainKey]()
    for slot: UInt8 in 0x82...0x95 {
      // Retired certificates occupy objects 5FC10D through 5FC120.
      let (sw, response) = try card.send(
        ins: 0xcb, p1: 0x3f, p2: 0xff, data: Data([0x5c, 3, 0x5f, 0xc1, slot - 0x82 + 0x0d]), le: 0)
      guard sw == 0x9000,
        let der = try? fieldData(0x70, fieldData(0x53, response)),
        let cert = SecCertificateCreateWithData(nil, der as CFData),
        let key = TKTokenKeychainKey(certificate: cert, objectID: NSNumber(value: slot)),
        let algorithm = PIVAlgorithm(type: key.keyType, bits: key.keySizeInBits)
      else { continue }
      let reference = "piv:\(serial):\(String(slot, radix: 16))"
      let tag = PIVAccess.tag(reference: reference, certificate: der)
      key.applicationTag = tag
      key.canSign = true
      key.canDecrypt = false
      key.canPerformKeyExchange = false
      key.label = "OpenDefence PIV \(String(slot, radix: 16))"
      key.constraints = [NSNumber(value: TKTokenOperation.signData.rawValue): "PIN"]
      token.keys[slot] = (algorithm, tag)
      keys.append(key)
    }
    guard !keys.isEmpty else { throw TKError(.tokenNotFound) }
    // The app supplies its validated certificate chain. Publish only key references.
    token.keychainContents?.fill(with: keys)
    return token
  }
}

private final class Token: TKSmartCardToken, TKTokenDelegate {
  var keys: [UInt8: (PIVAlgorithm, Data)] = [:]
  func createSession(_ token: TKToken) throws -> TKTokenSession { Session(token: self) }
}

private final class Session: TKSmartCardTokenSession, TKTokenSessionDelegate {
  func tokenSession(
    _ session: TKTokenSession, supports operation: TKTokenOperation, keyObjectID: Any,
    algorithm: TKTokenKeyAlgorithm
  ) -> Bool {
    guard operation == .signData, let slot = keyObjectID as? UInt8,
      let key = (token as? Token)?.keys[slot]
    else { return false }
    return algorithm.isAlgorithm(key.0.primitive)
  }

  func tokenSession(
    _ session: TKTokenSession, sign data: Data, keyObjectID: Any, algorithm: TKTokenKeyAlgorithm
  ) throws -> Data {
    guard let slot = keyObjectID as? UInt8, let (key, tag) = (token as? Token)?.keys[slot],
      algorithm.isAlgorithm(key.primitive), key.accepts(data.count)
    else { throw TKError(.badParameter) }
    guard PIVAccess.permits(tag) else { throw TKError(.authenticationFailed) }
    let arg = TKBERTLVRecord(tag: 0x81, value: data).data
    let command = TKBERTLVRecord(tag: 0x7c, value: Data([0x82, 0]) + arg).data
    let card = smartCard
    card.useExtendedLength = false
    card.useCommandChaining = true
    let (sw, response) = try card.send(
      ins: 0x87, p1: key.rawValue, p2: slot, data: command, le: 0)
    // Only the app verifies the PIN. Never ask the system to submit it again.
    if sw == 0x6982 { throw TKError(.authenticationFailed) }
    guard sw == 0x9000 else { throw TKError(.communicationError) }
    return try fieldData(0x82, fieldData(0x7c, response))
  }
}
func fieldData(_ tag: UInt8, _ data: Data) throws -> Data {
  let b = Array(data)
  guard b.count >= 2, b[0] == tag else { throw TKError(.corruptedData) }
  let n = Int(b[1])
  var start = 2
  var len = n
  if n >= 128 {
    guard n == 129 || n == 130, b.count >= 2 + n - 128 else { throw TKError(.corruptedData) }
    start += n - 128
    len = b[2..<start].reduce(0) { $0 * 256 + Int($1) }
  }
  guard start + len <= b.count else { throw TKError(.corruptedData) }
  return Data(b[start..<(start + len)])
}
