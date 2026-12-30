using System.Diagnostics;
using Microsoft.Web.WebView2.Core;

namespace FlWebBench;

// 浏览器主进程退出与 SDK 释放整组资源是两个信号，任一信号都不能代替另一项。
internal sealed record BrowserExit(uint Pid, CoreWebView2BrowserProcessExitKind Kind)
{
    public static Process Pin(int pid)
    {
        var process = Process.GetProcessById(pid);
        try
        {
            // 在确认 PID 属于当前页面时取得真实句柄。退出后不得按可能复用的 PID 重开进程。
            _ = process.SafeHandle;
            if (process.HasExited) throw new InvalidOperationException($"进程 {pid} 已提前退出");
            return process;
        }
        catch
        {
            process.Dispose();
            throw;
        }
    }

    private static string Describe(Process? process)
    {
        if (process == null) return "无";
        return process.HasExited ? $"{process.Id} 退出码={process.ExitCode}" : $"{process.Id} 运行中";
    }

    private static bool HasProgress(Process browser, Process? renderer, Task<BrowserExit> notification)
    {
        if (browser.HasExited && browser.ExitCode != 0) return false;
        if (notification.IsCompletedSuccessfully)
        {
            var notice = notification.Result;
            return notice.Pid == browser.Id && notice.Kind == CoreWebView2BrowserProcessExitKind.Normal;
        }
        return browser.HasExited || renderer is { HasExited: true, ExitCode: 0 };
    }

    public static async Task ConfirmAsync(
        Process browser, Process? renderer, Task<BrowserExit> notification, TimeSpan interval)
    {
        var clock = Stopwatch.StartNew();
        using var cancellation = new CancellationTokenSource();
        var processExit = browser.WaitForExitAsync(cancellation.Token);
        var finished = Task.WhenAll(processExit, notification);
        try
        {
            try
            {
                await finished.WaitAsync(interval);
            }
            catch (TimeoutException) when (HasProgress(browser, renderer, notification))
            {
                // 主文档已退出时，GPU 等子进程可能仍在回写缓存。仅在有实际进展时再等一个
                // 有界的资源释放阶段，不重复 Close，不接受缺少系统退出码或缺少 SDK 回执的结果。
                await finished.WaitAsync(interval);
            }
            var notice = await notification;
            if (notice.Pid != browser.Id || notice.Kind != CoreWebView2BrowserProcessExitKind.Normal || browser.ExitCode != 0)
                throw new InvalidOperationException("浏览器退出身份、类型或系统退出码不符");
        }
        catch (Exception error)
        {
            string sdk = notification.IsCompletedSuccessfully
                ? $"{notification.Result.Pid} {notification.Result.Kind}" : notification.Status.ToString();
            throw new InvalidOperationException(
                $"关闭 WebView2 失败，已等待 {clock.ElapsedMilliseconds}ms，浏览器={Describe(browser)}，" +
                $"渲染器={Describe(renderer)}，SDK={sdk}", error);
        }
        finally
        {
            cancellation.Cancel();
        }
    }
}
