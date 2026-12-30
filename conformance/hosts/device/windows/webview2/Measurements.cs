using System.Diagnostics;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace FlWebBench;

internal sealed class Measurements(Inputs input, TextWriter output)
{
    private static readonly JsonSerializerOptions JsonOptions = new() { DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull };
    private readonly string htmlHash = Inputs.Digest(input.Html);
    private readonly Dictionary<(string, int), string> seen = new();
    private byte[]? rgbaBuffer;
    private string? last;

    private static long Microseconds(Stopwatch timer) => timer.Elapsed.Ticks / TimeSpan.TicksPerMicrosecond;

    private static object Memory(int pid)
    {
        using var process = Process.GetProcessById(pid);
        process.Refresh();
        long current = process.WorkingSet64;
        long peak = process.PeakWorkingSet64;
        if (current <= 0 || peak < current) throw new InvalidDataException($"进程 {pid} 的工作集读数无效");
        return new { current, peak };
    }

    private byte[] ReadPixels(Stream png)
    {
        png.Position = 0;
        using var bitmap = new Bitmap(png);
        if (bitmap.Width != input.Scene.PixelWidth || bitmap.Height != input.Scene.PixelHeight)
            throw new InvalidDataException($"实际截图尺寸不符：{bitmap.Width}×{bitmap.Height}");
        int stride = checked(bitmap.Width * 4);
        // 每一步都按整帧覆盖。第一次分配计入冷启动，复用时不保留上一帧的图像副本。
        byte[] pixels = rgbaBuffer ??= new byte[checked(stride * bitmap.Height)];
        var rect = new Rectangle(0, 0, bitmap.Width, bitmap.Height);
        var data = bitmap.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        try
        {
            if (data.Stride == stride) Marshal.Copy(data.Scan0, pixels, 0, pixels.Length);
            else
                for (int y = 0; y < bitmap.Height; y++)
                    Marshal.Copy(data.Scan0 + y * data.Stride, pixels, y * stride, stride);
        }
        finally
        {
            bitmap.UnlockBits(data);
        }
        // Windows 的 Format32bppArgb 在内存中按 BGRA 排列。逐像素转换后再结束读回计时。
        for (int i = 0; i < pixels.Length; i += 4)
            (pixels[i], pixels[i + 2]) = (pixels[i + 2], pixels[i]);
        return pixels;
    }

    private static int Distance(byte[] pixels, int offset, int[] rgb) =>
        Math.Abs(pixels[offset] - rgb[0]) + Math.Abs(pixels[offset + 1] - rgb[1]) + Math.Abs(pixels[offset + 2] - rgb[2]);

    private object Verify(byte[] pixels, Step step)
    {
        int paper = 0, ink = 0;
        for (int i = 0; i < pixels.Length; i += 4)
        {
            if (pixels[i + 3] != 255) continue;
            if (Distance(pixels, i, input.Scene.Paper) <= 9) paper++;
            if (Distance(pixels, i, input.Scene.Ink) <= 90) ink++;
        }
        int total = pixels.Length / 4;
        if (paper <= total / 3 || ink <= total / 100)
            throw new InvalidDataException($"正文或主题不符：纸色 {paper}，墨色 {ink}");
        string rgba = Inputs.Digest(pixels);
        if (step.Stage is "scroll" or "turn" or "reflow" or "action" && rgba == last)
            throw new InvalidDataException("操作后画面未更新");
        var key = (step.Stage, step.Value);
        if (seen.TryGetValue(key, out string? previous) && previous != rgba)
            throw new InvalidDataException("重复操作对应的像素不一致");
        last = seen[key] = rgba;
        return new { rgba, paper, ink };
    }

    public async Task SampleAsync(Browser browser, Step step)
    {
        var scene = input.Scene;
        var timer = Stopwatch.StartNew();
        using var png = new MemoryStream();
        await browser.CaptureAsync(step, png);
        long ready = Microseconds(timer);
        byte[] pixels = ReadPixels(png);
        timer.Stop();
        long us = Microseconds(timer);
        if (ready <= 0 || us < ready) throw new InvalidDataException("采样时间无效");

        // 进程查询、校验和与记录写入均在图像读回后。三个进程的生存期峰值不能相加。
        int contentPid = await browser.RendererPidAsync();
        int browserPid = browser.BrowserPid;
        var row = new
        {
            backend = "webview2", item = scene.Item == "reader" ? null : scene.Item,
            theme = scene.Theme, mode = scene.Mode, width = scene.Width, height = scene.Height, dpr = scene.Dpr,
            html = htmlHash, font = input.FontHash, units = scene.Units,
            stage = step.Stage, index = step.Index, value = step.Value, us, phases = new { ready },
            host = Memory(Environment.ProcessId), contentPid, content = Memory(contentPid),
            webRuntime = browser.Runtime, browserPid, browser = Memory(browserPid),
            check = Verify(pixels, step),
        };
        output.WriteLine(JsonSerializer.Serialize(row, JsonOptions));
    }
}
