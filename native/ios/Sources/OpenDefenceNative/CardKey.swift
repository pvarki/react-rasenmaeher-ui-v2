import EnrollmentCore
import Foundation
import Security

/// A `SecKey` for a private key that is not in this device, such as a key on a security key.
/// WKWebView signs the TLS handshake with it in the app process.
///
/// The PIV driver of iOS offers the retired PIV slots for key management only, so the app makes
/// its own key with `SecKeyCreate` and a `SecKeyDescriptor`, version 4. Both are in a private
/// header of the Security framework (`SecKeyPriv.h`). The macOS app does the same in
/// `native/desktop/src/mac/cardkey.rs`.
///
/// The key answers two requests only: an ECDSA signature of a digest, and the raw RSA operation
/// on a padded block. The Security framework reduces all other signature algorithms to these, so
/// it does the hashing and the padding.
// shortcut: private API, fine for ad hoc builds only. Replace it with a CryptoTokenKit token extension before TestFlight or the App Store.
enum CardKey {
  /// Sign a digest (EC key, the result is an ASN.1 DER signature) or a padded block of the key
  /// size (RSA key).
  typealias Sign = (Data) throws -> Data

  /// The private key of a public key. `sign` makes the signatures.
  static func make(publicKey: SecKey, sign: @escaping Sign) throws -> SecKey {
    guard let create = secKeyCreate,
      let attributes = SecKeyCopyAttributes(publicKey) as? [String: Any],
      let type = attributes[kSecAttrKeyType as String] as? String,
      let bits = (attributes[kSecAttrKeySizeInBits as String] as? NSNumber)?.intValue
    else {
      throw EnrollmentError.KeyUnavailable
    }
    let ec = type == kSecAttrKeyTypeECSECPrimeRandom as String
    // The app offers P-384, RSA-4096 and RSA-2048 keys only.
    guard (ec ? [384] : [4096, 2048]).contains(bits) else {
      throw EnrollmentError.KeyUnavailable
    }
    let context = Context(
      sign: sign, publicKey: publicKey, block: bits / 8, ec: ec,
      attributes: [
        kSecAttrKeyType: type, kSecAttrKeySizeInBits: bits,
        kSecAttrKeyClass: kSecAttrKeyClassPrivate,
      ] as CFDictionary)
    // `initialize` takes this reference.
    let data = Unmanaged.passRetained(context).toOpaque()
    guard let key = create(nil, descriptor, data, 0, 0) else {
      Unmanaged<Context>.fromOpaque(data).release()
      throw EnrollmentError.KeyUnavailable
    }
    return key.takeRetainedValue()
  }

  private final class Context {
    let sign: Sign
    let publicKey: SecKey
    /// The size of the modulus or of one coordinate, in bytes.
    let block: Int
    let ec: Bool
    let attributes: CFDictionary

    init(sign: @escaping Sign, publicKey: SecKey, block: Int, ec: Bool, attributes: CFDictionary) {
      self.sign = sign
      self.publicKey = publicKey
      self.block = block
      self.ec = ec
      self.attributes = attributes
    }
  }

  /// The context of each live key, by the address of the key. Thus the code does not need the
  /// layout of the private `struct __SecKey`.
  private static var contexts: [UnsafeMutableRawPointer: Context] = [:]
  private static let lock = NSLock()

  private static func context(_ key: UnsafeMutableRawPointer?) -> Context? {
    guard let key else { return nil }
    return lock.withLock { contexts[key] }
  }

  private typealias Create =
    @convention(c) (
      CFAllocator?, UnsafeRawPointer, UnsafeRawPointer?, Int, UInt32
    ) -> Unmanaged<SecKey>?

  private static let secKeyCreate: Create? = {
    guard let handle = dlopen(nil, RTLD_NOW), let symbol = dlsym(handle, "SecKeyCreate") else {
      return nil
    }
    return unsafeBitCast(symbol, to: Create.self)
  }()

  /// `kSecKeyOperationTypeSign`.
  private static let signOperation = 0
  /// `kSecKeyOperationModeCheckIfSupported`.
  private static let checkMode = 1

  private static let initialize:
    @convention(c) (UnsafeMutableRawPointer?, UnsafeRawPointer?, Int, UInt32) -> Int32 = {
      key, data, _, _ in
      guard let key, let data else { return -1 }
      let context = Unmanaged<Context>.fromOpaque(data).takeRetainedValue()
      CardKey.lock.withLock { CardKey.contexts[key] = context }
      return 0
    }

  private static let destroy: @convention(c) (UnsafeMutableRawPointer?) -> Void = { key in
    guard let key else { return }
    _ = CardKey.lock.withLock { CardKey.contexts.removeValue(forKey: key) }
  }

  private static let blockSize: @convention(c) (UnsafeMutableRawPointer?) -> Int = { key in
    CardKey.context(key)?.block ?? 0
  }

  private static let copyDictionary:
    @convention(c) (UnsafeMutableRawPointer?) -> UnsafeMutableRawPointer? = { key in
      CardKey.context(key).map { Unmanaged.passRetained($0.attributes).toOpaque() }
    }

  private static let copyPublicKey:
    @convention(c) (UnsafeMutableRawPointer?) -> UnsafeMutableRawPointer? = { key in
      CardKey.context(key).map { Unmanaged.passRetained($0.publicKey).toOpaque() }
    }

  /// Two keys of the same type and size have the same attributes, so compare the keys.
  private static let isEqual:
    @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?) -> Bool = { a, b in
      guard let first = CardKey.context(a), let second = CardKey.context(b) else { return false }
      return first === second
    }

  /// `copyOperationResult`: a null object means "not this algorithm", and the framework then
  /// asks for a simpler one.
  private static let operation:
    @convention(c) (
      UnsafeMutableRawPointer?, Int, UnsafeRawPointer?, UnsafeRawPointer?, Int, UnsafeRawPointer?,
      UnsafeRawPointer?, UnsafeMutablePointer<Unmanaged<CFError>?>?
    ) -> UnsafeMutableRawPointer? = { key, operation, algorithm, _, mode, input, _, failure in
      guard let context = CardKey.context(key), let algorithm else { return nil }
      let asked = Unmanaged<CFString>.fromOpaque(algorithm).takeUnretainedValue()
      let wanted =
        context.ec
        ? SecKeyAlgorithm.ecdsaSignatureDigestX962 : SecKeyAlgorithm.rsaSignatureRaw
      guard operation == CardKey.signOperation, asked == wanted.rawValue else {
        return Unmanaged.passRetained(kCFNull).toOpaque()
      }
      if mode == CardKey.checkMode {
        return Unmanaged.passRetained(kCFBooleanTrue).toOpaque()
      }
      do {
        guard let input else { throw EnrollmentError.KeyUnavailable }
        let data = Unmanaged<CFData>.fromOpaque(input).takeUnretainedValue() as Data
        return Unmanaged.passRetained(try context.sign(data) as CFData).toOpaque()
      } catch {
        failure?.pointee = Unmanaged.passRetained(
          CFErrorCreate(nil, kCFErrorDomainOSStatus, CFIndex(errSecAuthFailed), nil))
        return nil
      }
    }

  /// `SecKeyDescriptor`, version 4, in C layout. The app sets no callback in the other fields.
  private static let descriptor: UnsafeRawPointer = {
    let pointer = UnsafeMutableRawPointer.allocate(byteCount: 184, alignment: 8)
    pointer.initializeMemory(as: UInt8.self, repeating: 0, count: 184)
    func put<T>(_ function: T, at offset: Int) {
      pointer.storeBytes(
        of: unsafeBitCast(function, to: UnsafeRawPointer.self), toByteOffset: offset,
        as: UnsafeRawPointer.self)
    }
    pointer.storeBytes(of: UInt32(4), toByteOffset: 0, as: UInt32.self)
    pointer.storeBytes(
      of: UnsafeRawPointer(strdup("OpenDefenceCardKey")!), toByteOffset: 8,
      as: UnsafeRawPointer.self)
    put(initialize, at: 24)
    put(destroy, at: 32)
    // 40 to 79: rawSign, rawVerify, encrypt, decrypt, compute.
    put(blockSize, at: 80)
    put(copyDictionary, at: 88)
    // 96 to 143: describe, getAlgorithmID, copyPublic, copyWrapKey, copyUnwrapKey, copyExternalRepresentation.
    put(copyPublicKey, at: 144)
    put(operation, at: 152)
    put(isEqual, at: 160)
    // 168 to 183: createDuplicate, setParameter.
    return UnsafeRawPointer(pointer)
  }()
}
