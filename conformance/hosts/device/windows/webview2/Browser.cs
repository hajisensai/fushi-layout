using System.Text.Json;
using Microsoft.Web.WebView2.Core;

namespace FlWebBench;

internal sealed class Browser(Inputs input) : IAsyncDisposable
{
    private const string Page = "https://fl-bench.invalid/index.html";
    private const string Font = "https://fl-bench.invalid/font.ttf";
    private readonly TaskCompletionSource exited = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private TaskCompletionSource? loading;
    private CoreWebView2Environment environment = null!;
    private CoreWebView2Controller? controller;
    private CoreWebView2 view = null!;
    private Exception? failure;
    private int pages;
    private int fonts;

    public int BrowserPid => checked((int)view.BrowserProcessId);
    public string Runtime => environment.BrowserVersionString;

    private async Task InitializeAsync()
    {
        // 禁止环境变量把本次测试重定向到另一个用户目录，或覆盖隔离参数。
        foreach (string name in new[] { "WEBVIEW2_USER_DATA_FOLDER", "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
                                       "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER" })
        {
            if (!string.IsNullOrEmpty(Environment.GetEnvironmentVariable(name)))
                throw new InvalidOperationException($"存在 WebView2 外部配置 {name}");
        }
        var options = new CoreWebView2EnvironmentOptions
        {
            ExclusiveUserDataFolderAccess = true,
            ReleaseChannels = CoreWebView2ReleaseChannels.Stable,
            AdditionalBrowserArguments = "--disable-background-networking --disable-renderer-backgrounding " +
                "--disable-background-timer-throttling --disable-backgrounding-occluded-windows " +
                "--host-resolver-rules=\"MAP * ~NOTFOUND\"",
        };
        environment = await CoreWebView2Environment.CreateAsync(null, input.Profile, options);
        string actual = Path.TrimEndingDirectorySeparator(Path.GetFullPath(environment.UserDataFolder));
        if (!string.Equals(actual, input.Profile, StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("浏览器用户目录与本轮指定路径不符");
        environment.BrowserProcessExited += (_, e) =>
        {
            if (e.BrowserProcessExitKind == CoreWebView2BrowserProcessExitKind.Failed)
                Abort("浏览器进程异常退出");
            exited.TrySetResult();
        };

        // HWND_MESSAGE 是 SDK 支持的不可见宿主。只让子控件绘制，不创建可见顶层窗口。
        controller = await environment.CreateCoreWebView2ControllerAsync(new IntPtr(-3));
        controller.ShouldDetectMonitorScaleChanges = false;
        controller.RasterizationScale = input.Scene.Dpr;
        controller.BoundsMode = CoreWebView2BoundsMode.UseRawPixels;
        controller.Bounds = new Rectangle(0, 0, input.Scene.PixelWidth, input.Scene.PixelHeight);
        controller.IsVisible = true;
        view = controller.CoreWebView2;
        view.Settings.AreDevToolsEnabled = false;
        view.Settings.AreHostObjectsAllowed = false;
        view.Settings.IsWebMessageEnabled = false;
        view.Settings.AreDefaultScriptDialogsEnabled = false;
        view.Settings.IsPasswordAutosaveEnabled = false;
        view.Settings.IsGeneralAutofillEnabled = false;
        view.AddWebResourceRequestedFilter("*", CoreWebView2WebResourceContext.All, CoreWebView2WebResourceRequestSourceKinds.All);
        view.WebResourceRequested += ServeResource;
        view.NavigationStarting += (_, e) =>
        {
            if (loading != null && e.Uri == Page && !e.IsRedirected) return;
            e.Cancel = true;
            Abort("禁止文档重定向或非计划导航");
        };
        view.NavigationCompleted += (_, e) =>
        {
            if (!e.IsSuccess || view.Source != Page || e.HttpStatusCode != 200)
                Abort($"页面加载失败：{e.WebErrorStatus}，HTTP {e.HttpStatusCode}");
            else loading?.TrySetResult();
        };
        view.FrameNavigationStarting += (_, e) => { e.Cancel = true; Abort("禁止子文档"); };
        view.NewWindowRequested += (_, e) => { e.Handled = true; Abort("禁止新窗口"); };
        view.DownloadStarting += (_, e) => { e.Cancel = true; e.Handled = true; Abort("禁止下载"); };
        view.LaunchingExternalUriScheme += (_, e) => { e.Cancel = true; Abort("禁止外部协议"); };
        view.PermissionRequested += (_, e) => { e.State = CoreWebView2PermissionState.Deny; Abort("禁止权限申请"); };
        view.ProcessFailed += (_, e) => Abort($"WebView2 进程失败：{e.ProcessFailedKind}");
    }

    private void Abort(string reason)
    {
        failure ??= new InvalidOperationException(reason);
        loading?.TrySetException(failure);
    }

    private void ServeResource(object? sender, CoreWebView2WebResourceRequestedEventArgs e)
    {
        const string headers = "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Type: ";
        // 不做路径映射，不读取网站或本机其它文件。脚本许可由清单内的 CSP 按内容摘要限定。
        if (e.Request.Method == "GET" && e.Request.Uri == Page &&
            e.ResourceContext == CoreWebView2WebResourceContext.Document && loading != null)
        {
            pages++;
            e.Response = environment.CreateWebResourceResponse(new MemoryStream(input.Html, false), 200, "OK",
                "Content-Security-Policy: base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n" +
                headers + "text/html; charset=utf-8");
        }
        else if (e.Request.Method == "GET" && e.Request.Uri == Font && e.ResourceContext == CoreWebView2WebResourceContext.Font)
        {
            fonts++;
            e.Response = environment.CreateWebResourceResponse(new MemoryStream(input.Font, false), 200, "OK", headers + "font/ttf");
        }
        else
        {
            e.Response = environment.CreateWebResourceResponse(null, 403, "Forbidden", "");
            Abort($"出现未授权的资源请求：{e.ResourceContext}");
        }
    }

    private async Task LoadAsync()
    {
        int previous = pages;
        loading = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        try
        {
            view.Navigate(Page);
            await loading.Task;
            if (pages != previous + 1) throw new InvalidDataException("没有独立重载本轮内存文档");
        }
        finally
        {
            loading = null;
        }
    }

    private async Task ExecuteAsync(Step step)
    {
        // 等待清单脚本返回的 Promise，不能把脚本异常、null 或编码后的字符串当成数值回执。
        string expression = $"({input.Scene.Script})({JsonSerializer.Serialize(step.Op)},{step.Value})";
        string args = JsonSerializer.Serialize(new { expression, awaitPromise = true, returnByValue = true });
        string response = await view.CallDevToolsProtocolMethodAsync("Runtime.evaluate", args);
        using var json = JsonDocument.Parse(response);
        var root = json.RootElement;
        if (root.TryGetProperty("exceptionDetails", out var exception))
            throw new InvalidOperationException($"网页操作异常：{exception}");
        var result = root.GetProperty("result");
        if (fonts == 0 || !MatchesNumber(result, step.Value))
            throw new InvalidDataException($"字体未读入或网页状态与目标不符：{result}");
    }

    private static bool MatchesNumber(JsonElement result, int expected)
    {
        if (result.GetProperty("type").GetString() != "number") return false;
        if (result.TryGetProperty("value", out var value)) return value.GetDouble() == expected;
        // 竖排回到原点时 -scrollX 是负零。CDP 把它放在 unserializableValue 中，其他非有限值均拒绝。
        return expected == 0 && result.TryGetProperty("unserializableValue", out var special) && special.GetString() == "-0";
    }

    public async Task CaptureAsync(Step step, Stream png)
    {
        if (controller == null) await InitializeAsync();
        if (failure != null) throw failure;
        if (step.Op == "load") await LoadAsync();
        await ExecuteAsync(step);
        await view.CapturePreviewAsync(CoreWebView2CapturePreviewImageFormat.Png, png);
        if (failure != null) throw failure;
    }

    public async Task<int> RendererPidAsync()
    {
        // 同一目录可能有预备渲染进程。只接受本帧顶层文档所在的唯一渲染进程。
        uint frameId = view.FrameId;
        var processes = await environment.GetProcessExtendedInfosAsync();
        if (failure != null) throw failure;
        if (frameId == 0 || view.FrameId != frameId) throw new InvalidOperationException("采样期间主文档已更换");
        var renderer = processes.Single(p => p.ProcessInfo.Kind == CoreWebView2ProcessKind.Renderer &&
            p.AssociatedFrameInfos.Any(f => f.FrameId == frameId && f.Source == Page &&
                f.FrameKind == CoreWebView2FrameKind.MainFrame));
        return checked((int)renderer.ProcessInfo.ProcessId);
    }

    public async ValueTask DisposeAsync()
    {
        if (controller == null) return;
        controller.Close();
        await exited.Task.WaitAsync(TimeSpan.FromSeconds(10));
        if (failure != null) throw failure;
    }
}
