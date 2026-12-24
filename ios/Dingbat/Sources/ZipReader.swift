import Compression
import Foundation

/// A zip's central directory (web unzip()). Stored and deflated entries only.
struct ZipArchive {
    struct Entry {
        var name: String
        var method: UInt16
        var crc: UInt32
        var compSize: Int
        var size: Int
        var localOffset: Int
    }

    /// The most an entry may unpack to: the largest DS cartridge, as on the
    /// web and desktop (`ZIP_ENTRY_MAX`). A header can claim anything.
    static let entryMax = 512 << 20

    let entries: [Entry]
    /// Read in place: a DS game's zip is hundreds of MiB, so no copies of it.
    private let zip: Data

    init?(_ zip: Data) {
        self.zip = zip
        let z0 = zip.startIndex, zn = zip.count
        // End of central directory: scan back over a comment of up to 64 KiB.
        var eocd = -1
        var i = zn - 22
        while i >= max(0, zn - 22 - 0xFFFF) {
            if Self.u32(zip, i) == 0x0605_4B50 { eocd = i; break }
            i -= 1
        }
        guard eocd >= 0 else { return nil }
        let count = Self.u16(zip, eocd + 10)
        var p = Self.u32(zip, eocd + 16)
        var entries: [Entry] = []
        for _ in 0..<count {
            guard Self.u32(zip, p) == 0x0201_4B50 else { break }
            let nlen = Self.u16(zip, p + 28), xlen = Self.u16(zip, p + 30), clen = Self.u16(zip, p + 32)
            let name = p + 46 + nlen <= zn ? zip.subdata(in: (z0 + p + 46)..<(z0 + p + 46 + nlen)) : Data()
            entries.append(Entry(name: String(decoding: name, as: UTF8.self),
                                 method: UInt16(Self.u16(zip, p + 10)), crc: UInt32(Self.u32(zip, p + 16)),
                                 compSize: Self.u32(zip, p + 20), size: Self.u32(zip, p + 24),
                                 localOffset: Self.u32(zip, p + 42)))
            p += 46 + nlen + xlen + clen
        }
        self.entries = entries
    }

    private static func u16(_ z: Data, _ o: Int) -> Int {
        o >= 0 && o + 2 <= z.count ? Int(z[z.startIndex + o]) | Int(z[z.startIndex + o + 1]) << 8 : 0
    }
    private static func u32(_ z: Data, _ o: Int) -> Int {
        o >= 0 && o + 4 <= z.count ? u16(z, o) | u16(z, o + 2) << 16 : 0
    }

    func entry(_ name: String) -> Entry? { entries.first { $0.name == name } }

    func data(_ e: Entry) -> Data? {
        let z0 = zip.startIndex, lh = e.localOffset
        guard Self.u32(zip, lh) == 0x0403_4B50 else { return nil }
        let start = lh + 30 + Self.u16(zip, lh + 26) + Self.u16(zip, lh + 28)
        guard e.size <= Self.entryMax, start + e.compSize <= zip.count else { return nil }
        let range = (z0 + start)..<(z0 + start + e.compSize)
        switch e.method {
        case 0: return zip.subdata(in: range)
        case 8: return inflate(range, size: e.size)
        default: return nil
        }
    }

    /// Raw deflate (Apple's COMPRESSION_ZLIB is raw RFC 1951), of `range`,
    /// into exactly `size` bytes (at most `entryMax`).
    private func inflate(_ range: Range<Int>, size: Int) -> Data? {
        guard size > 0 else { return Data() }
        guard !range.isEmpty, size <= Self.entryMax else { return nil }
        var out = Data(count: size)
        let n = out.withUnsafeMutableBytes { dst in
            zip.withUnsafeBytes { z in
                compression_decode_buffer(dst.bindMemory(to: UInt8.self).baseAddress!, size,
                                          z.bindMemory(to: UInt8.self).baseAddress! + (range.lowerBound - zip.startIndex),
                                          range.count, nil, COMPRESSION_ZLIB)
            }
        }
        return n == size ? out : nil
    }
}

/// What a zip added to the library holds (web zipGame): the first ROM inside
/// and the largest image (box art), or, for a dingbat export, the ROM and box
/// art its info.json names, and the progress it can restore.
enum ZipReader {
    struct Result {
        var name: String
        var rom: Data
        var art: Data?
    }

    struct Contents {
        var rom: Result?
        /// The archive and its info.json, when there is progress to restore.
        var progress: (zip: ZipArchive, info: [String: Any])?
    }

    static func extractRom(from zip: Data) -> Result? { read(zip)?.rom }

    /// nil: not a zip.
    static func read(_ data: Data) -> Contents? {
        guard let zip = ZipArchive(data) else { return nil }
        let romExts = RomLibrary.romExtensions
        let imgExts: Set<String> = ["png", "jpg", "jpeg", "webp", "gif"]
        func ext(_ n: String) -> String { (n as NSString).pathExtension.lowercased() }
        func base(_ n: String) -> String { (n as NSString).lastPathComponent }
        let visible = zip.entries.filter { !$0.name.hasSuffix("/") && !base($0.name).hasPrefix(".") &&
                                           !$0.name.hasPrefix("__MACOSX") }
        // One of our own exports says what each file is (info.json): its box
        // art is the file it calls box art, or there is none; guessing would
        // make the library thumbnail or a printed photo the cover.
        let info = zip.entry("info.json").flatMap { $0.size <= ExportCore.infoMax ? zip.data($0) : nil }
            .flatMap(ExportCore.exportInfo)
        let kinds = info.map(ExportCore.exportKinds)
        let ofKind = { (k: String) in kinds.flatMap { kinds in zip.entries.first { kinds[$0.name] == k } } }
        // The entry's name becomes the game's, whatever info.json calls it.
        let usable = { (e: ZipArchive.Entry) in romExts.contains(ext(e.name)) && RomLibrary.validName(base(e.name)) }
        var out = Contents(rom: nil, progress: info.flatMap { ExportCore.hasProgress($0) ? (zip, $0) : nil })
        // (info.json says which file is the game, not what a game may be: the
        // extension check holds for it too)
        guard let romEntry = ofKind("rom").flatMap({ usable($0) ? $0 : nil })
                ?? visible.first(where: usable),
              let rom = zip.data(romEntry) else { return out }
        // Anyone else's zip: the largest image is almost always the box art.
        let art = kinds != nil ? ofKind("art").flatMap { zip.data($0) }
            : visible.filter { imgExts.contains(ext($0.name)) }.max { $0.size < $1.size }.flatMap { zip.data($0) }
        out.rom = Result(name: base(romEntry.name), rom: rom, art: art)
        return out
    }
}
