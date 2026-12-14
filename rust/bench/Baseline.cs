using System;
using System.IO;
using System.Text;
using System.Threading.Tasks;

namespace MiniView.WebView2App
{
    // Compiled in place of MainForm.Regression.cs only for the isolated comparison.
    internal sealed partial class MainForm
    {
        private static readonly string BenchDir = Environment.GetEnvironmentVariable("BONIU_BENCH_DIR");

        private static void Record(string message)
        {
            long micros = (DateTime.UtcNow.Ticks - 621355968000000000L) / 10;
            File.AppendAllText(Path.Combine(BenchDir, "events.txt"), micros + " " + message + "\n", new UTF8Encoding(false));
        }

        protected override void OnShown(EventArgs e)
        {
            FormClosing -= OnFormClosing;
            Record("window:" + Handle.ToInt64());
            base.OnShown(e);
        }

        private async Task RunRegressionAsync()
        {
            webView.CoreWebView2.WebMessageReceived += delegate(object sender, Microsoft.Web.WebView2.Core.CoreWebView2WebMessageReceivedEventArgs e)
            {
                string message = e.TryGetWebMessageAsString();
                if (message.StartsWith("bench:", StringComparison.Ordinal)) Record(message);
            };
            webView.NavigateToString(File.ReadAllText(Path.Combine(BenchDir, "fixture.html"), Encoding.UTF8));
            while (!IsDisposed && !isQuitting && !webViewSuspended)
            {
                await Task.Delay(250);
            }
            if (webViewSuspended) Record("suspended");
        }
    }
}
