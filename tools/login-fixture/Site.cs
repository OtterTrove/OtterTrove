// Only compiled into the integration-test helper. Intercept every WebView request.
using System;
using System.Linq;
using System.Text;
using System.IO;
using System.Threading.Tasks;
using System.Runtime.InteropServices;
using Microsoft.Web.WebView2.Core;
namespace OtterTrove.SourceLogin {
    internal sealed partial class LoginWindow {
        [DllImport("user32")] static extern IntPtr GetWindowDpiAwarenessContext(IntPtr hwnd);
        [DllImport("user32")] static extern bool AreDpiAwarenessContextsEqual(IntPtr a, IntPtr b);
        [DllImport("user32")] static extern uint GetDpiForWindow(IntPtr hwnd);
        partial void InstallTestSite(){
            var data=Directory.GetParent(Directory.GetParent(policy.profile).FullName).FullName;
            var mode=File.ReadAllText(Path.Combine(data,"scenario"));
            var trace=Path.Combine(data,"assertions");
            Action<bool,string> check=(value,label)=>{File.AppendAllText(trace,(value?"PASS ":"FAIL ")+label+"\n");if(!value)throw new Exception(label);};
            var env=Core.Environment;
            Core.AddWebResourceRequestedFilter("*",CoreWebView2WebResourceContext.All);
            Core.WebResourceRequested+=(s,e)=>{
                var path=new Uri(e.Request.Uri).AbsolutePath;
                var body=path=="/account"?"<a href='/logout'>Sign out</a>":path=="/challenge"?"<form id='challenge-form'></form><a href='/logout'>Sign out</a>":"<input type=password>";
                e.Response=env.CreateWebResourceResponse(new MemoryStream(Encoding.UTF8.GetBytes(body)),200,"OK","Content-Type: text/html; charset=utf-8");
            };
            Core.NavigationCompleted+=async(s,e)=>{
                if(!e.IsSuccess)return;
                try{
                    var u=new Uri(Core.Source);
                    if(u.IdnHost!=policy.host){
                        check(!record.Enabled,"third party capture disabled");
                        Core.Navigate("https://"+policy.host+"/challenge");return;
                    }
                    var cm=Core.CookieManager;
                    if(u.AbsolutePath=="/login"){
                        check(!(await cm.GetCookiesAsync(u.AbsoluteUri)).Any(c=>c.Name=="_jdb_session"),"clean private session");
                        check(AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(Handle),new IntPtr(-4)),"PMv2 "+GetDpiForWindow(Handle)+" DPI");
                        if(mode=="wait")return;
                        var c=cm.CreateCookie("_jdb_session","fixture"+mode,policy.host,"/");c.IsSecure=true;c.IsHttpOnly=true;cm.AddOrUpdateCookie(c);
                        var ignored=cm.CreateCookie("ignored_fixture","unused",policy.host,"/");cm.AddOrUpdateCookie(ignored);
                        Core.Navigate("https://identity.example.invalid/login");return;
                    }
                    if(u.AbsolutePath=="/challenge"){
                        await CaptureAccount();
                        check(!waitingForAck && feedback.Text.Contains("尚未确认"),"challenge refused");
                        Core.Navigate("https://"+policy.host+"/account");return;
                    }
                    if(u.AbsolutePath=="/account"){
                        check(record.Enabled,"native record button enabled");record.PerformClick();
                    }
                }catch {output.WriteLine("{\"event\":\"unavailable\"}");saving=false;Close();}
            };
        }
    }
}
