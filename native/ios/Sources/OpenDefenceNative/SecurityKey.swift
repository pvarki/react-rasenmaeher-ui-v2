import CryptoTokenKit
import EnrollmentCore
import Foundation
import Security
import UIKit
import YubiKit

/// Keys on a security key with PIV, such as a YubiKey, in the USB-C port (iOS 16 and later).
///
/// The app makes each key in a free retired slot (82 to 95). It never touches the slots 9a, 9c,
/// 9d and 9e, which other programs use, nor a retired slot that holds a key or a certificate.
/// The PIVToken extension signs TLS requests. The app signs enrollment requests directly.
///
/// Key generation needs the PIV management key: the default key, or a key that the card keeps
/// behind the PIN, as Yubico Authenticator sets it up. Signatures need the PIN. The app asks for
/// it, and keeps it in memory until the user removes the card. The Android app does the same in
/// `SecurityKey.kt`.
final class SecurityKey: @unchecked Sendable {
  static let shared = SecurityKey()

  static let prefix = "piv:"
  /// The default PIV management key, for 3DES and AES-192.
  // shortcut: a custom management key without PIN protection is not supported, ask for it if users need that.
  private static let defaultManagementKey = Data((0..<24).map { UInt8($0 % 8 + 1) })
  static let retired: [PIV.Slot] = (0x82...0x95).compactMap { PIV.Slot(rawValue: $0) }
  /// The PIVMAN protected data and its management key, as ykman writes them.
  private static let tagProtected: TKTLVTag = 0x88
  private static let tagManagementKey: TKTLVTag = 0x89

  /// One card operation at a time: a second connection fails while one is open.
  private let lock = NSLock()
  private let state = NSLock()
  /// The PIN the card took. A refused PIN is dropped, so the app never tries it again.
  private var pin: String?
  private var removed: [() -> Void] = []
  private var watch: NSKeyValueObservation?
  private var wasAttached = false
  /// The view controller that shows the PIN prompt.
  weak var host: UIViewController?

  /// Follow the security keys that the user plugs in and removes.
  func start() {
    PIVAccess.revoke()
    guard PIVAccess.enabled else { return }
    // YubiKit logs each card request in debug builds.
    Logs.configure(logLevel: .warning)
    state.withLock {
      guard watch == nil, let manager = TKSmartCardSlotManager.default else { return }
      wasAttached = attached()
      watch = manager.observe(\.slotNames, options: [.new]) { [weak self] _, _ in self?.changed() }
    }
  }

  func setEnabled(_ enabled: Bool) throws {
    guard PIVAccess.setEnabled(enabled) else { throw EnrollmentError.KeyUnavailable }
    if enabled {
      start()
      return
    }
    PIVAccess.revoke()
    let observation = state.withLock {
      pin = nil
      defer { watch = nil }
      return watch
    }
    observation?.invalidate()
    changed()
  }

  private func changed() {
    let now = attached()
    let listeners: [() -> Void] = state.withLock {
      defer { wasAttached = now }
      guard wasAttached, !now else { return [] }
      pin = nil
      return removed
    }
    for listener in listeners { listener() }
  }

  /// Run the listener when the user removes a security key.
  func onRemoved(_ listener: @escaping () -> Void) {
    state.withLock { removed.append(listener) }
  }

  /// The simulator has no smart card slots, so it never sees a security key.
  func attached() -> Bool {
    guard PIVAccess.enabled else { return false }
    return TKSmartCardSlotManager.default?.slotNames.contains {
      $0.localizedCaseInsensitiveContains("YubiKey")
    }
      ?? false
  }

  static func isReference(_ reference: String) -> Bool { reference.hasPrefix(prefix) }

  /// Whether the security key of the key reference is plugged in.
  func present(_ reference: String) -> Bool {
    guard attached(), let (serial, _) = try? Self.parse(reference) else { return false }
    return (try? with { try await $0.getSerialNumber() == serial }) ?? false
  }

  /// Make a key pair in a free retired slot. Return the key reference and the raw public key.
  func generate(_ algorithm: KeyAlgorithm) throws -> (String, Data) {
    try with { session in
      let type: PIV.KeyType =
        switch algorithm {
        case .ecdsaP384: .ec(.secp384r1)
        case .rsa4096: .rsa(.bits4096)
        case .rsa2048: .rsa(.bits2048)
        }
      // shortcut: firmware before 5.3 cannot show a key without a certificate, so the app does not use it. Read the attestation if users need such keys.
      guard await session.supports(.metadata) else { throw EnrollmentError.HardwareUnavailable }
      var free: PIV.Slot?
      for slot in Self.retired where free == nil {
        if await self.isFree(session, slot) { free = slot }
      }
      guard let slot = free else { throw EnrollmentError.HardwareUnavailable }
      try await self.asOfficer(session)
      let key: PublicKey
      do {
        key = try await session.generateKey(in: slot, type: type)
      } catch {
        throw EnrollmentError.HardwareUnavailable
      }
      return (Self.reference(try await session.getSerialNumber(), slot), try Self.raw(key))
    }
  }

  /// A new slot does not have a certificate or a token key yet.
  func signCsr(_ reference: String, message: Data) throws -> Data {
    try with { session in
      let slot = try await self.slot(session, reference)
      let key = try await session.getMetadata(in: slot).publicKey
      try await self.unlock(session)
      switch key {
      case .rsa(let rsa):
        return try await session.sign(
          message, in: slot, keyType: .rsa(rsa.size), using: .pkcs1v15(.sha384))
      case .ec:
        return try await session.sign(
          message, in: slot, keyType: .ec(.secp384r1), using: .hash(.sha384))
      default: throw EnrollmentError.KeyUnavailable
      }
    }
  }

  /// Look up the extension key before asking for the PIN. Never hold a card session
  /// while the system opens a session for the token driver.
  func privateKey(_ reference: String, tag: Data, expected: Data) throws -> SecKey {
    guard PIVAccess.enabled else { throw EnrollmentError.HardwareUnavailable }
    let query: [CFString: Any] = [
      kSecClass: kSecClassKey, kSecAttrKeyClass: kSecAttrKeyClassPrivate,
      kSecAttrAccessGroup: kSecAttrAccessGroupToken, kSecAttrApplicationTag: tag,
      kSecReturnRef: true, kSecMatchLimit: kSecMatchLimitAll,
    ]
    var result: CFTypeRef?
    guard SecItemCopyMatching(query as CFDictionary, &result) == errSecSuccess,
      let keys = result as? [SecKey],
      let key = keys.first(where: { key in
        let attrs = SecKeyCopyAttributes(key) as? [CFString: Any]
        return (attrs?[kSecAttrTokenID] as? String)?.hasPrefix(PIVAccess.driver + ":") == true
          && SecKeyCopyPublicKey(key).flatMap { SecKeyCopyExternalRepresentation($0, nil) as Data? }
            == expected
      })
    else {
      throw PluginError(
        code: "ReconnectSecurityKey", message: "Reconnect the security key and try again.")
    }
    try with { session in
      let slot = try await self.slot(session, reference)
      guard try Self.raw(try await session.getMetadata(in: slot).publicKey) == expected
      else { throw EnrollmentError.KeyUnavailable }
      try await self.unlock(session)
    }
    return key
  }

  /// Keep the device certificate in the slot of its key, so the slot shows its callsign and
  /// deployment.
  func storeCertificate(_ reference: String, der: Data) throws {
    try with { session in
      let slot = try await self.slot(session, reference)
      guard let cert = SecCertificateCreateWithData(nil, der as CFData),
        let key = SecCertificateCopyKey(cert),
        let publicKey = SecKeyCopyExternalRepresentation(key, nil),
        try Self.raw(try await session.getMetadata(in: slot).publicKey) == publicKey as Data
      else { throw EnrollmentError.InvalidCertificate }
      try await self.asOfficer(session)
      try await session.putCertificate(X509Cert(der: der), in: slot)
    }
  }

  /// A retired slot with a key or a certificate.
  struct UsedSlot {
    let reference: String
    let name: String
    let certificate: Data?
  }

  /// The retired slots in use on the plugged-in card. Reading them needs no PIN.
  func used() throws -> [UsedSlot] {
    try with { session in
      let serial = try await session.getSerialNumber()
      var used: [UsedSlot] = []
      for slot in Self.retired where !(await self.isFree(session, slot)) {
        used.append(
          UsedSlot(
            reference: Self.reference(serial, slot), name: Self.name(slot),
            certificate: try? await session.getCertificate(in: slot).der))
      }
      return used
    }
  }

  /// The key reference of a retired slot, such as "82", on the plugged-in card.
  func reference(ofSlot name: String) throws -> String {
    guard let slot = Self.retired.first(where: { Self.name($0) == name.lowercased() }) else {
      throw EnrollmentError.KeyUnavailable
    }
    return try with { Self.reference(try await $0.getSerialNumber(), slot) }
  }

  /// The raw public key and the certificate of a slot.
  func keyAndCertificate(_ reference: String) throws -> (Data, Data) {
    try with { session in
      let slot = try await self.slot(session, reference)
      guard let certificate = try? await session.getCertificate(in: slot).der else {
        throw EnrollmentError.InvalidCertificate
      }
      return (try Self.raw(try await session.getMetadata(in: slot).publicKey), certificate)
    }
  }

  /// Remove the key and the certificate of the slot. With `publicKey`, only if the slot still
  /// holds that key.
  func clear(_ reference: String, publicKey: Data?) throws {
    try with { session in
      let slot = try await self.slot(session, reference)
      // Another key in the slot, such as after another device cleared it, stays.
      if let publicKey,
        try Self.raw(try await session.getMetadata(in: slot).publicKey) != publicKey
      {
        return
      }
      try await self.asOfficer(session)
      if await session.supports(.moveDelete) {
        try await session.deleteKey(in: slot)
      } else {
        // Older firmware cannot delete a key. A new key over it removes the old one.
        _ = try await session.generateKey(in: slot, type: .ec(.secp384r1))
      }
      try await session.deleteCertificate(in: slot)
    }
  }

  /// Run work with the plugged-in card. Never call this on the main thread: it waits for the
  /// card and for the PIN prompt.
  private func with<T>(_ work: @escaping (PIVSession) async throws -> T) throws -> T {
    try lock.withLock {
      guard attached() else { throw EnrollmentError.HardwareUnavailable }
      var result: Result<T, Error> = .failure(EnrollmentError.KeyUnavailable)
      let done = DispatchSemaphore(value: 0)
      Task.detached {
        do {
          guard let device = try await USBSmartCardConnection.availableDevices().first else {
            throw EnrollmentError.HardwareUnavailable
          }
          let connection = try await USBSmartCardConnection.makeConnection(slot: device)
          do {
            result = .success(
              try await work(try await PIVSession.makeSession(connection: connection)))
          } catch {
            result = .failure(error)
          }
          await connection.close(error: nil)
        } catch {
          result = .failure(error)
        }
        done.signal()
      }
      done.wait()
      do {
        return try result.get()
      } catch let error as EnrollmentError {
        throw error
      } catch {
        throw EnrollmentError.KeyUnavailable
      }
    }
  }

  private static func name(_ slot: PIV.Slot) -> String { String(format: "%02x", slot.rawValue) }

  private static func reference(_ serial: UInt, _ slot: PIV.Slot) -> String {
    "\(prefix)\(serial):\(name(slot))"
  }

  /// The serial and the retired slot of a key reference. Reject any other slot.
  static func parse(_ reference: String) throws -> (UInt, PIV.Slot) {
    let parts = reference.dropFirst(prefix.count).split(
      separator: ":", omittingEmptySubsequences: false)
    guard isReference(reference), parts.count == 2, let serial = UInt(parts[0]),
      let slot = retired.first(where: { name($0) == parts[1] })
    else {
      throw EnrollmentError.KeyUnavailable
    }
    return (serial, slot)
  }

  /// The slot of the key reference, on this card only.
  private func slot(_ session: PIVSession, _ reference: String) async throws -> PIV.Slot {
    let (serial, slot) = try Self.parse(reference)
    guard try await session.getSerialNumber() == serial else {
      throw EnrollmentError.KeyUnavailable
    }
    return slot
  }

  /// The public key as `SecKeyCopyExternalRepresentation` gives it: X9.63 or PKCS #1.
  static func raw(_ key: PublicKey) throws -> Data {
    switch key {
    case .ec(let key): key.x963
    case .rsa(let key): key.pkcs1
    default: throw EnrollmentError.KeyUnavailable
    }
  }

  private func isFree(_ session: PIVSession, _ slot: PIV.Slot) async -> Bool {
    guard await missing({ _ = try await session.getMetadata(in: slot) }) else { return false }
    return await missing { _ = try await session.getCertificate(in: slot) }
  }

  private func missing(_ read: () async throws -> Void) async -> Bool {
    do {
      try await read()
      return false
    } catch let error as PIVSessionError {
      let status = error.responseStatus?.status
      return status == .referencedDataNotFound || status == .fileNotFound
    } catch {
      // An unreadable object counts as in use.
      return false
    }
  }

  /// Authenticate with the default management key, or else with the key that the card keeps
  /// behind the PIN.
  private func asOfficer(_ session: PIVSession) async throws {
    if (try? await session.authenticate(with: Self.defaultManagementKey)) != nil { return }
    try await unlock(session)
    guard let stored = try? await session.getObject(objectId: PIV.ObjectId.pivmanProtected),
      let outer = TKBERTLVRecord(from: stored), outer.tag == Self.tagProtected,
      let key = TKBERTLVRecord.sequenceOfRecords(from: outer.value)?
        .first(where: { $0.tag == Self.tagManagementKey })?.value
    else {
      throw EnrollmentError.HardwareUnavailable
    }
    try await session.authenticate(with: key)
  }

  /// Verify the PIN, asking the user if the app has none.
  private func unlock(_ session: PIVSession) async throws {
    var message = "Enter the PIN of your security key."
    while true {
      guard let given = state.withLock({ pin }) ?? PinPrompt.ask(message, on: host) else {
        throw EnrollmentError.KeyUnavailable
      }
      switch try await session.verifyPin(given) {
      case .success:
        state.withLock { pin = given }
        return
      case .fail(let left):
        state.withLock { pin = nil }
        message = "Wrong PIN. \(left) tries left."
      case .pinLocked:
        state.withLock { pin = nil }
        throw EnrollmentError.KeyUnavailable
      }
    }
  }
}

/// The common names of the subject and the issuer of a DER certificate, and its end of validity.
func certificateNames(_ der: Data) -> (subject: String, issuer: String, notAfter: Date)? {
  func records(_ record: TKTLVRecord?) -> [TKTLVRecord] {
    record.flatMap { TKBERTLVRecord.sequenceOfRecords(from: $0.value) } ?? []
  }
  // Name: SEQUENCE OF SET OF SEQUENCE { OID, value }. 2.5.4.3 is the common name.
  func commonName(_ name: TKTLVRecord) -> String? {
    records(name).flatMap(records).map(records).first {
      $0.first?.value == Data([0x55, 0x04, 0x03])
    }
    .flatMap { $0.count == 2 ? String(data: $0[1].value, encoding: .utf8) : nil }
  }
  var fields = records(records(TKBERTLVRecord(from: der)).first)
  // The version is an optional [0] field.
  if fields.first?.tag == 0xA0 { fields.removeFirst() }
  // serialNumber, signature, issuer, validity, subject.
  guard fields.count >= 5, let issuer = commonName(fields[2]), let subject = commonName(fields[4]),
    let end = records(fields[3]).last, let text = String(data: end.value, encoding: .ascii)
  else {
    return nil
  }
  let format = DateFormatter()
  format.locale = Locale(identifier: "en_US_POSIX")
  format.timeZone = TimeZone(identifier: "UTC")
  // UTCTime has two year digits, from 1950 to 2049. GeneralizedTime has four.
  format.dateFormat = end.tag == 0x17 ? "yyMMddHHmmss'Z'" : "yyyyMMddHHmmss'Z'"
  format.twoDigitStartDate = Date(timeIntervalSince1970: -631_152_000)
  guard let notAfter = format.date(from: text) else { return nil }
  return (subject, issuer, notAfter)
}
