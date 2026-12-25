using System.Buffers.Binary;
using System.Globalization;
using VGAudio.Codecs.CriHca;
using VGAudio.Containers.Hca;
using VGAudio.Containers.Wave;
using VGAudio.Utilities;

if (args.Length is not (2 or 3) || (args.Length == 3 && args[2] != "--encrypt-from-stdin"))
    throw new ArgumentException("usage: Encoder INPUT.wav OUTPUT.hca [--encrypt-from-stdin]");

var pcm = new WaveReader().ReadFormat(File.ReadAllBytes(args[0]));
var config = new HcaConfiguration { Bitrate = 224000 };
var hca = new HcaWriter().GetFile(pcm, config);
if (args.Length == 3)
{
    // The caller sends the effective 64-bit key through stdin. Never echo it.
    var keyText = Console.In.ReadToEnd().Trim();
    if (keyText.Length != 16 || !ulong.TryParse(keyText, NumberStyles.HexNumber,
            CultureInfo.InvariantCulture, out var keyCode) || keyCode == 0)
        throw new ArgumentException("invalid BYO HCA key input");
    EncryptType56(hca, new CriHcaKey(keyCode));
}
File.WriteAllBytes(args[1], hca);

static void EncryptType56(byte[] hca, CriHcaKey key)
{
    var data = hca.AsSpan();
    if (data.Length < 96 || !data[..4].SequenceEqual("HCA\0"u8)
        || BinaryPrimitives.ReadUInt16BigEndian(data[4..6]) != 0x0200
        || BinaryPrimitives.ReadUInt16BigEndian(data[6..8]) != 96
        || !data.Slice(8, 4).SequenceEqual("fmt\0"u8)
        || !data.Slice(24, 4).SequenceEqual("comp"u8)
        || !data.Slice(40, 4).SequenceEqual("ciph"u8)
        || BinaryPrimitives.ReadUInt16BigEndian(data[44..46]) != 0)
        throw new InvalidDataException("unsupported HCA encoder output");

    var frameCount = BinaryPrimitives.ReadInt32BigEndian(data[16..20]);
    var frameSize = BinaryPrimitives.ReadUInt16BigEndian(data[28..30]);
    if (frameCount <= 0 || frameSize < 8 || 96L + (long)frameCount * frameSize != data.Length)
        throw new InvalidDataException("invalid HCA frame layout");

    var crc = new Crc16(0x8005);
    if (crc.Compute(hca, 96) != 0)
        throw new InvalidDataException("invalid HCA header checksum");
    BinaryPrimitives.WriteUInt16BigEndian(data[44..46], 56);
    BinaryPrimitives.WriteUInt16BigEndian(data[94..96], crc.Compute(hca, 94));
    if (crc.Compute(hca, 96) != 0)
        throw new InvalidDataException("invalid encrypted HCA header checksum");

    for (var i = 0; i < frameCount; i++)
    {
        var offset = 96 + i * frameSize;
        var frame = data.Slice(offset, frameSize);
        var copy = frame.ToArray();
        if (crc.Compute(copy, frameSize) != 0 || copy[0] != 0xff || copy[1] != 0xff)
            throw new InvalidDataException("invalid plain HCA frame checksum");
        for (var j = 0; j < frameSize - 2; j++)
            frame[j] = key.EncryptionTable[frame[j]];
        if (frame[0] != 0xff || frame[1] != 0xff)
            throw new InvalidDataException("invalid encrypted HCA sync");
        copy = frame[..(frameSize - 2)].ToArray();
        BinaryPrimitives.WriteUInt16BigEndian(frame[(frameSize - 2)..], crc.Compute(copy, copy.Length));
        copy = frame.ToArray();
        if (crc.Compute(copy, frameSize) != 0)
            throw new InvalidDataException("invalid encrypted HCA frame checksum");
    }
}
