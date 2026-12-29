using FlWebBench;
using Kind = Microsoft.Web.WebView2.Core.CoreWebView2BrowserProcessExitKind;

if (!OperatingSystem.IsWindows()) throw new PlatformNotSupportedException("需要 Windows 进程句柄");
if (args is ["--child"])
{
    Console.WriteLine("ready");
    return Console.ReadLine() switch { "0" or null => 0, "7" => 7, _ => 2 };
}
if (args.Length != 0) throw new ArgumentException("测试入口不接受外部程序或进程号");

static async Task RejectAsync<T>(Task confirmation, int pid) where T : Exception
{
    try { await confirmation.WaitAsync(TimeSpan.FromSeconds(60)); }
    catch (InvalidOperationException error) when (error.InnerException is T)
    {
        if (!error.Message.Contains($"浏览器={pid}") || !error.Message.Contains("SDK="))
            throw new InvalidDataException("退出诊断缺少浏览器进程号或 SDK 确认状态", error);
        return;
    }
    throw new InvalidOperationException("错误的退出信号被接受");
}

static async Task CheckPairAsync(bool sdkFirst, Kind kind = Kind.Normal, int code = 0, bool wrongPid = false)
{
    await using var browser = await Child.StartAsync();
    int pid = browser.Handle.Id;
    var sdk = new TaskCompletionSource<BrowserExit>(TaskCreationOptions.RunContinuationsAsynchronously);
    var notice = new BrowserExit((uint)(wrongPid ? Environment.ProcessId : pid), kind);
    var confirmation = BrowserExit.ConfirmAsync(browser.Handle, null, sdk.Task, TimeSpan.FromSeconds(30));
    if (sdkFirst) sdk.SetResult(notice);
    await browser.ExitAsync(code);
    if (!sdkFirst) sdk.SetResult(notice);
    if (kind == Kind.Normal && code == 0 && !wrongPid) await confirmation;
    else await RejectAsync<InvalidOperationException>(confirmation, pid);
}

static async Task CheckOneSignalAsync(bool sdkFirst, bool missing)
{
    await using var browser = await Child.StartAsync();
    int pid = browser.Handle.Id;
    var sdk = new TaskCompletionSource<BrowserExit>(TaskCreationOptions.RunContinuationsAsynchronously);
    var notice = new BrowserExit((uint)pid, Kind.Normal);
    if (sdkFirst) sdk.SetResult(notice);
    else await browser.ExitAsync();
    if (missing)
    {
        // 另一侧始终不放行。不能把单边成功或无限等待当成通过。
        await RejectAsync<TimeoutException>(
            BrowserExit.ConfirmAsync(browser.Handle, null, sdk.Task, TimeSpan.FromSeconds(10)), pid);
        return;
    }
    var first = new FirstTimeout();
    var confirmation = first.Start(() => BrowserExit.ConfirmAsync(browser.Handle, null, sdk.Task, TimeSpan.FromSeconds(10)));
    await first.AdvanceAsync();
    if (sdkFirst) await browser.ExitAsync();
    else sdk.SetResult(notice);
    await confirmation;
}

static async Task CheckProgressAsync(int? rendererCode)
{
    await using var browser = await Child.StartAsync();
    await using var renderer = await Child.StartAsync();
    var sdk = new TaskCompletionSource<BrowserExit>(TaskCreationOptions.RunContinuationsAsynchronously);
    var first = new FirstTimeout();
    var confirmation = first.Start(() =>
        BrowserExit.ConfirmAsync(browser.Handle, renderer.Handle, sdk.Task, TimeSpan.FromSeconds(10)));
    if (rendererCode is int code) await renderer.ExitAsync(code);
    await first.AdvanceAsync();
    if (rendererCode != 0)
    {
        if (!confirmation.IsCompleted) throw new InvalidOperationException("没有正常退出的进程却继续等待");
        await RejectAsync<TimeoutException>(confirmation, browser.Handle.Id);
        return;
    }
    // 进入第二阶段才允许浏览器结束和通知到达。
    await browser.ExitAsync();
    sdk.SetResult(new BrowserExit((uint)browser.Handle.Id, Kind.Normal));
    await confirmation;
}

await CheckPairAsync(sdkFirst: false);
await CheckPairAsync(sdkFirst: true);
await CheckPairAsync(sdkFirst: true, wrongPid: true);
await CheckPairAsync(sdkFirst: false, kind: Kind.Failed);
await CheckPairAsync(sdkFirst: true, code: 7);
Console.WriteLine("两种顺序、错误 PID、SDK 异常、系统非零退出码均符合预期");
await Task.WhenAll(
    CheckOneSignalAsync(true, missing: true), CheckOneSignalAsync(false, missing: true),
    CheckOneSignalAsync(true, missing: false), CheckOneSignalAsync(false, missing: false),
    CheckProgressAsync(rendererCode: null), CheckProgressAsync(rendererCode: 7), CheckProgressAsync(rendererCode: 0));
Console.WriteLine("缺失或迟到任一信号、无进展超时、渲染器异常和正常退出后的延迟回收均符合预期");
return 0;
