using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace FlWebBench;

internal sealed record Step(string Stage, int Index, string Op, int Value);

internal sealed record Scenario(
    string Item, string Theme, string Mode, int Width, int Height, int Dpr, int Units, int Count,
    string Html, string Script, Step[] Steps, int[] Paper, int[] Ink)
{
    public int PixelWidth => Width * Dpr;
    public int PixelHeight => Height * Dpr;
}

internal sealed record Manifest(int Schema, string Font, Scenario[] Cases);

internal sealed record Inputs(Scenario Scene, byte[] Html, byte[] Font, string FontHash, string Output, string Profile)
{
    public static string Digest(byte[] data) => Convert.ToHexString(SHA256.HashData(data)).ToLowerInvariant();

    private static byte[] ReadAsset(string name, string expected)
    {
        byte[] data = File.ReadAllBytes(Path.Combine(AppContext.BaseDirectory, name));
        if (data.Length == 0 || Digest(data) != expected)
            throw new InvalidDataException($"{name} 与构建时的输入不匹配");
        return data;
    }

    public static Inputs Load(string[] args)
    {
        if (args.Length != 5 || !Path.IsPathFullyQualified(args[3]) || !Path.IsPathFullyQualified(args[4]) ||
            !args[3].EndsWith(".jsonl", StringComparison.OrdinalIgnoreCase))
            throw new ArgumentException("用法：FlWebBench <内容类型> <主题> <排向> <新建的绝对 .jsonl 路径> <独立的绝对空目录>");

        string? hash = Assembly.GetExecutingAssembly().GetCustomAttributes<AssemblyMetadataAttribute>()
            .Single(m => m.Key == "ScenarioHash").Value;
        var bytes = ReadAsset("scenarios.json", hash ?? throw new InvalidDataException("缺少清单摘要"));
        var manifest = JsonSerializer.Deserialize<Manifest>(bytes, new JsonSerializerOptions
        {
            PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
            UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow,
        });
        if (manifest is not { Schema: 1, Cases.Length: 36 })
            throw new InvalidDataException("Windows 采样清单不完整");
        var scene = manifest.Cases.SingleOrDefault(c => c.Item == args[0] && c.Theme == args[1] && c.Mode == args[2])
            ?? throw new ArgumentException("无此内容类型、主题和排向的组合");
        var font = ReadAsset("font.ttf", manifest.Font);
        string output = Path.GetFullPath(args[3]);
        string profile = Path.TrimEndingDirectorySeparator(Path.GetFullPath(args[4]));
        if (File.Exists(output)) throw new IOException("拒绝覆盖已有采样结果");
        if (output.StartsWith(profile + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
            throw new ArgumentException("测量结果必须在临时浏览器目录之外");
        Directory.CreateDirectory(profile);
        if (Directory.EnumerateFileSystemEntries(profile).Any() ||
            File.GetAttributes(profile).HasFlag(FileAttributes.ReparsePoint))
            throw new ArgumentException("必须提供独立的空目录作为 WebView2 用户数据目录");
        return new Inputs(scene, Encoding.UTF8.GetBytes(scene.Html), font, manifest.Font, output, profile);
    }
}

internal static class Program
{
    // 消息泵只负责在 STA 上处理 WebView2 回调，无主窗体、任务栏图标或焦点切换。
    [STAThread]
    private static int Main(string[] args)
    {
        Application.SetUnhandledExceptionMode(UnhandledExceptionMode.ThrowException);
        ApplicationConfiguration.Initialize();
        int exit = 2;
        using var pump = new Control();
        _ = pump.Handle;
        pump.BeginInvoke(async () =>
        {
            try
            {
                await MeasureAsync(Inputs.Load(args));
                exit = 0;
            }
            catch (Exception error)
            {
                using var diagnostics = Console.OpenStandardError();
                diagnostics.Write(Encoding.UTF8.GetBytes($"WebView2 采样失败：{error}\n"));
            }
            finally
            {
                Application.ExitThread();
            }
        });
        Application.Run();
        return exit;
    }

    private static async Task MeasureAsync(Inputs input)
    {
        using var stream = new FileStream(input.Output, FileMode.CreateNew, FileAccess.Write, FileShare.Read);
        using var writer = new StreamWriter(stream, new UTF8Encoding(false)) { AutoFlush = true, NewLine = "\n" };
        var measurements = new Measurements(input, writer);
        Exception? samplingFailure = null;
        try
        {
            await using var browser = new Browser(input);
            foreach (var step in input.Scene.Steps)
            {
                try
                {
                    await measurements.SampleAsync(browser, step).WaitAsync(TimeSpan.FromSeconds(30));
                }
                catch (Exception error)
                {
                    // 先保留失败步骤，避免释放资源时抛出的第二个异常覆盖首因。
                    samplingFailure = new InvalidOperationException($"{step.Stage}[{step.Index}] 目标值 {step.Value}", error);
                    break;
                }
            }
        }
        catch (Exception shutdownFailure) when (samplingFailure != null)
        {
            throw new AggregateException("采样与浏览器关闭均失败", samplingFailure, shutdownFailure);
        }
        if (samplingFailure != null) throw samplingFailure;
    }
}
