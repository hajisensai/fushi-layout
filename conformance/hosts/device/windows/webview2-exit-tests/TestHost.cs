using System.Diagnostics;
using FlWebBench;

// 只模拟 SDK 回执的类型和送达顺序，不引用 WebView2 包，不启动浏览器。
namespace Microsoft.Web.WebView2.Core
{
    internal enum CoreWebView2BrowserProcessExitKind { Normal, Failed }
}

// 两个角色均运行同一测试程序，通过管道确认就绪、释放和真实退出码。
internal sealed class Child(Process child, Process handle) : IAsyncDisposable
{
    public Process Handle => handle;

    public static async Task<Child> StartAsync()
    {
        var start = new ProcessStartInfo(Environment.ProcessPath!)
        {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true, RedirectStandardOutput = true
        };
        if (Path.GetFileNameWithoutExtension(start.FileName).Equals("dotnet", StringComparison.OrdinalIgnoreCase))
            start.ArgumentList.Add(typeof(Child).Assembly.Location);
        start.ArgumentList.Add("--child");
        var process = Process.Start(start) ?? throw new InvalidOperationException("子进程启动失败");
        try
        {
            if (await process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(60)) != "ready")
                throw new InvalidOperationException("子进程未就绪");
            return new Child(process, BrowserExit.Pin(process.Id));
        }
        catch
        {
            process.StandardInput.Close();
            process.Dispose();
            throw;
        }
    }

    public async Task ExitAsync(int code = 0)
    {
        await child.StandardInput.WriteLineAsync(code.ToString());
        await child.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(60));
        if (child.ExitCode != code) throw new InvalidOperationException($"子进程退出码不符：{child.ExitCode}");
    }

    public async ValueTask DisposeAsync()
    {
        try
        {
            // 未获释放的进程在管道关闭后自行结束。
            child.StandardInput.Close();
            await child.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(60));
        }
        finally
        {
            handle.Dispose();
            child.Dispose();
        }
    }
}

// 测试端至少扣住一个信号，因此首个异步恢复点就是生产代码的首轮超时。
// 收到恢复通知后才推进测试，避免用固定延时猜测调度顺序。
internal sealed class FirstTimeout : SynchronizationContext
{
    private readonly TaskCompletionSource<Action> resume = new(TaskCreationOptions.RunContinuationsAsynchronously);

    public override void Post(SendOrPostCallback callback, object? state)
    {
        if (!resume.TrySetResult(() => callback(state))) base.Post(callback, state);
    }

    public Task Start(Func<Task> confirm)
    {
        var parent = Current;
        SetSynchronizationContext(this);
        try { return confirm(); }
        finally { SetSynchronizationContext(parent); }
    }

    public async Task AdvanceAsync()
    {
        var callback = await resume.Task.WaitAsync(TimeSpan.FromSeconds(60));
        callback();
    }
}
