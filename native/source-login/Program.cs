using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

namespace OtterTrove.SourceLogin
{
    internal class Policy
    {
        public string id { get; set; }
        public string url { get; set; }
        public string host { get; set; }
        public string[] required { get; set; }
        public string[] optional { get; set; }
        public string profile { get; set; }
    }
    internal sealed partial class LoginWindow : Form
    {
        readonly Policy policy;
        readonly WebView2 browser = new WebView2 { Dock = DockStyle.Fill };
        readonly Label origin = new Label { AutoSize = true, Anchor = AnchorStyles.Left };
        readonly Label feedback = new Label { Dock = DockStyle.Bottom, Height = 36, TextAlign = ContentAlignment.MiddleLeft };
        readonly Button record = new Button { Text = "记录 Cookies", AutoSize = true, Enabled = false };
        bool saving, waitingForAck, loading = true;
        ulong navigation;
        readonly TextWriter output;
        readonly TextReader input;
        readonly JavaScriptSerializer json = new JavaScriptSerializer();
        public LoginWindow(Policy p, TextReader stdin, TextWriter stdout)
        {
            policy = p; input = stdin; output = stdout;
            AutoScaleMode = AutoScaleMode.Dpi; AutoScaleDimensions = new SizeF(96, 96);
            Text = "来源登录 · " + p.id + " · 片獭"; Width = 1000; Height = 780; MinimumSize = new Size(600, 400);
            Icon = System.Drawing.Icon.ExtractAssociatedIcon(Application.ExecutablePath);
            var bar = new FlowLayoutPanel { Dock = DockStyle.Top, AutoSize = true, Padding = new Padding(6), WrapContents = true };
            var cancel = new Button { Text = "取消", AutoSize = true }; cancel.Click += (s, e) => { if (!saving) Close(); };
            bar.Controls.Add(record); bar.Controls.Add(cancel); bar.Controls.Add(origin);
            Controls.Add(browser); Controls.Add(feedback); Controls.Add(bar);
            feedback.Visible = false;
            feedback.TextChanged += (s, e) => feedback.Visible = feedback.Text.Length > 0;
            record.Click += async (s, e) => await CaptureAccount();
            Shown += async (s, e) => { WatchParent(); await Start(); };
            FormClosing += (s, e) => { if (saving && e.CloseReason == CloseReason.UserClosing) e.Cancel = true; };
        }
        async void WatchParent()
        {
            try
            {
                for (; ; )
                {
                    var line = await Task.Run(() => input.ReadLine());
                    if (IsDisposed) return;
                    if (line == null || line == "saved" || line == "cancel") { saving = false; Close(); return; }
                    if (line == "retry") { waitingForAck = false; saving = false; feedback.Text = "保存失败，原凭据未替换。可重试或取消。"; UpdateBar(); }
                }
            }
            catch { if (!IsDisposed) { saving = false; Close(); } }
        }
        CoreWebView2 Core => browser.CoreWebView2;
        bool Current(out Uri u)
        {
            if (!Uri.TryCreate(Core?.Source, UriKind.Absolute, out u)) return false;
            return u.Scheme == "https" && u.IsDefaultPort && u.UserInfo.Length == 0 &&
                string.Equals(u.IdnHost, policy.host, StringComparison.OrdinalIgnoreCase);
        }
        void UpdateBar()
        {
            bool allowed = Current(out var u);
            origin.Text = u != null && u.Scheme == "https" ? "当前网站  " + u.Authority : "正在打开登录网站…";
            record.Enabled = allowed && !saving && !loading;
        }
        partial void InstallTestSite();
        async Task Start()
        {
            try
            {
                var env = await CoreWebView2Environment.CreateAsync(null, policy.profile);
                var opts = env.CreateCoreWebView2ControllerOptions(); opts.IsInPrivateModeEnabled = true;
                await browser.EnsureCoreWebView2Async(env, opts);
                Core.Settings.IsWebMessageEnabled = false; Core.Settings.AreHostObjectsAllowed = false;
                Core.Settings.IsPasswordAutosaveEnabled = false; Core.Settings.IsGeneralAutofillEnabled = false;
                Core.Settings.AreDevToolsEnabled = false; Core.Settings.AreDefaultContextMenusEnabled = false;
                Core.Settings.AreBrowserAcceleratorKeysEnabled = false;
                Core.NewWindowRequested += (s, e) => { e.Handled = true; };
                Core.LaunchingExternalUriScheme += (s, e) => e.Cancel = true;
                Core.DownloadStarting += (s, e) => e.Cancel = true;
                Core.PermissionRequested += (s, e) => e.State = CoreWebView2PermissionState.Deny;
                Core.NavigationStarting += (s, e) =>
                {
                    if (!Uri.TryCreate(e.Uri, UriKind.Absolute, out var url) || url.Scheme != "https" || url.UserInfo.Length != 0) { e.Cancel = true; return; }
                    navigation = e.NavigationId; loading = true; UpdateBar();
                };
                Core.SourceChanged += (s, e) => UpdateBar();
                Core.NavigationCompleted += (s, e) => { if (e.NavigationId == navigation) { loading = !e.IsSuccess; UpdateBar(); } };
                browser.AllowExternalDrop = false;
                Core.ContainsFullScreenElementChanged += (s, e) => { if (Core.ContainsFullScreenElement) _ = Core.ExecuteScriptAsync("document.exitFullscreen().catch(()=>{})"); };
                InstallTestSite();
                Core.Navigate(policy.url);
                output.WriteLine("{\"event\":\"opened\"}");
            }
            catch
            {
                output.WriteLine("{\"event\":\"unavailable\"}"); saving = false; Close();
            }
        }
        async Task CaptureAccount()
        {
            if (saving || loading || !Current(out var url)) return;
            saving = true; UpdateBar();
            try
            {
                var id = navigation;
                // Evaluate only boolean login evidence, never input values, page HTML or tokens.
                var loggedIn = await Core.ExecuteScriptAsync(@"(() => !document.querySelector('input[type=password],#challenge-form,#challenge-running') && !/^(Just a moment|Checking your browser|Attention Required)/i.test(document.title) && Array.from(document.querySelectorAll('a[href],form[action]')).some(e => { try { const u = new URL(e.getAttribute('href') || e.getAttribute('action'), location.href); return u.origin === location.origin && /(?:logout|sign[_-]?out)/i.test(u.pathname + u.search); } catch { return false; } }))()");
                if (loggedIn != "true") { feedback.Text = "尚未确认登录。请完成验证并返回带有退出登录入口的账号页面。"; return; }
                var cookies = await Core.CookieManager.GetCookiesAsync(url.AbsoluteUri);
                if (loading || navigation != id || !Current(out var current) || current != url) { feedback.Text = "网页地址已变化，请确认当前网站后重试。"; return; }
                var allowed = new HashSet<string>(policy.required.Concat(policy.optional));
                var rows = cookies.Where(c => allowed.Contains(c.Name) && c.Value.Length > 0 && (c.IsSession || c.Expires.ToUniversalTime() > DateTime.UtcNow)).Select(c => new
                {
                    name = c.Name,
                    value = c.Value,
                    domain = c.Domain.TrimStart('.').ToLowerInvariant(),
                    host_only = !c.Domain.StartsWith("."),
                    path = c.Path,
                    secure = c.IsSecure,
                    expires = c.IsSession ? (long?)null : new DateTimeOffset(c.Expires.ToUniversalTime()).ToUnixTimeSeconds()
                }).Where(c => c.domain == policy.host || (!c.host_only && policy.host == "www." + c.domain)).ToArray();
                if (policy.required.Any(k => !rows.Any(c => c.name == k))) { feedback.Text = "未找到完整的账号 Cookie。原凭据未变更。"; return; }
                output.WriteLine(json.Serialize(new { @event = "capture", records = rows }));
                waitingForAck = true; feedback.Text = "正在保存到此来源…"; return;
            }
            catch { feedback.Text = "未能读取此登录会话，原凭据未变更。"; }
            finally { if (!IsDisposed && !waitingForAck) { saving = false; UpdateBar(); } }
        }
        [STAThread]
        public static int Main()
        {
            try
            {
                var input = new StreamReader(Console.OpenStandardInput(), Encoding.UTF8);
                var output = new StreamWriter(Console.OpenStandardOutput(), new UTF8Encoding(false)) { AutoFlush = true };
                var p = new JavaScriptSerializer().Deserialize<Policy>(input.ReadLine());
                Application.EnableVisualStyles(); Application.SetCompatibleTextRenderingDefault(false);
                using (var form = new LoginWindow(p, input, output)) Application.Run(form);
                return 0;
            }
            catch { return 1; }
        }
    }
}
