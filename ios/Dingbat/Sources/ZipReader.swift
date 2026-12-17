import Compression
import Foundation

/// The web's unzip(): read a zip's central directory, take the first ROM
/// inside and the largest image (box art), or, for a dingbat export, the
/// ROM and box art its info.json names. Stored and deflated entries only.
enum ZipReader {
    struct Result {
        var name: String
        var rom: Data
        var art: Data?
    }

    private struct Entry {
        var name: String
        var method: UInt16
        var compSize: Int
        var size: Int
        var localOffset: Int
    }

    /// The most an entry may unpack to: the largest DS cartridge, as on the
    /// web and desktop (`ZIP_ENTRY_MAX`). A header can claim anything.
    static let entryMax = 512 << 20

    static func extractRom(from zip: Data) -> Result? {
        // Read in place: a DS game's zip is hundreds of MiB, so no copies of it.
        let z0 = zip.startIndex, zn = zip.count
        func u8(_ o: Int) -> Int { Int(zip[z0 + o]) }
        func u16(_ o: Int) -> Int { o >= 0 && o + 2 <= zn ? u8(o) | u8(o + 1) << 8 : 0 }
        func u32(_ o: Int) -> Int { o >= 0 && o + 4 <= zn ? u16(o) | u16(o + 2) << 16 : 0 }

        // End of central directory: scan back over a comment of up to 64 KiB.
        var eocd = -1
        var i = zn - 22
        while i >= max(0, zn - 22 - 0xFFFF) {
            if u32(i) == 0x0605_4B50 { eocd = i; break }
            i -= 1
        }
        guard eocd >= 0 else { return nil }
        let count = u16(eocd + 10)
        var p = u32(eocd + 16)
        var entries: [Entry] = []
        for _ in 0..<count {
            guard u32(p) == 0x0201_4B50 else { break }
            let method = UInt16(u16(p + 10))
            let comp = u32(p + 20), size = u32(p + 24)
            let nlen = u16(p + 28), xlen = u16(p + 30), clen = u16(p + 32)
            let off = u32(p + 42)
            let nameBytes = p + 46 + nlen <= zn ? zip.subdata(in: (z0 + p + 46)..<(z0 + p + 46 + nlen)) : Data()
            let name = String(decoding: nameBytes, as: UTF8.self)
            entries.append(Entry(name: name, method: method, compSize: comp, size: size, localOffset: off))
            p += 46 + nlen + xlen + clen
        }

        func data(_ e: Entry) -> Data? {
            let lh = e.localOffset
            guard u32(lh) == 0x0403_4B50 else { return nil }
            let start = lh + 30 + u16(lh + 26) + u16(lh + 28)
            guard e.size <= entryMax, start + e.compSize <= zn else { return nil }
            let range = (z0 + start)..<(z0 + start + e.compSize)
            switch e.method {
            case 0: return zip.subdata(in: range)
            case 8: return inflate(zip, range, size: e.size)
            default: return nil
            }
        }

        let romExts = RomLibrary.romExtensions
        let imgExts: Set<String> = ["png", "jpg", "jpeg", "webp", "gif"]
        func ext(_ n: String) -> String { (n as NSString).pathExtension.lowercased() }
        func base(_ n: String) -> String { (n as NSString).lastPathComponent }
        let visible = entries.filter { !$0.name.hasSuffix("/") && !base($0.name).hasPrefix(".") &&
                                       !$0.name.hasPrefix("__MACOSX") }
        // One of our own exports says what each file is (info.json): its box
        // art is the file it calls box art, or there is none; guessing would
        // make the library thumbnail or a printed photo the cover.
        let kinds = ExportCore.exportKinds(entries.first { $0.name == "info.json" }.flatMap { data($0) })
        let ofKind = { (k: String) in kinds.flatMap { kinds in entries.first { kinds[$0.name] == k } } }
        // The entry's name becomes the game's, whatever info.json calls it.
        let usable = { (e: Entry) in romExts.contains(ext(e.name)) && RomLibrary.validName(base(e.name)) }
        // (info.json says which file is the game, not what a game may be: the
        // extension check holds for it too)
        guard let romEntry = ofKind("rom").flatMap({ usable($0) ? $0 : nil })
                ?? visible.first(where: usable),
              let rom = data(romEntry) else { return nil }
        // Anyone else's zip: the largest image is almost always the box art.
        let art = kinds != nil ? ofKind("art").flatMap { data($0) }
            : visible.filter { imgExts.contains(ext($0.name)) }.max { $0.size < $1.size }.flatMap { data($0) }
        return Result(name: base(romEntry.name), rom: rom, art: art)
    }

    /// Raw deflate (Apple's COMPRESSION_ZLIB is raw RFC 1951), of `range`
    /// of `zip`, into exactly `size` bytes (at most `entryMax`).
    private static func inflate(_ zip: Data, _ range: Range<Int>, size: Int) -> Data? {
        guard size > 0 else { return Data() }
        guard !range.isEmpty, size <= entryMax else { return nil }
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
