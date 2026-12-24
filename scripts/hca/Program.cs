using VGAudio.Containers.Hca;
using VGAudio.Containers.Wave;
var pcm = new WaveReader().ReadFormat(File.ReadAllBytes(args[0]));
var config = new HcaConfiguration { Bitrate = 224000 };
File.WriteAllBytes(args[1], new HcaWriter().GetFile(pcm, config));
