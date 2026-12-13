// Per-user companion for the Windows ChatGPT client. No window injection,
// key hooks, transcript access, account credentials or inference proxy.
using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Text;
using System.Text.RegularExpressions;
using System.Windows.Forms;
using System.Windows.Automation;
using System.Threading.Tasks;
using System.Diagnostics;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.IO;
using System.Web.Script.Serialization;
using Microsoft.Win32;

internal sealed class ModelRow {
    public string provider {get;set;}
    public string model {get;set;}
    public string label {get;set;}
    public string detail {get;set;}
    public bool available {get;set;}
}
internal sealed class Reply {
    public ModelRow[] models {get;set;}
    public bool opened {get;set;}
    public string error {get;set;}
}
internal static class Picker {
    public static Reply Call(ModelRow choice) {
        var file=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"Orchester","orchester-desktop.exe");
        var json=new JavaScriptSerializer {MaxJsonLength=262144};
        var info=new ProcessStartInfo(file,"--chatgpt-worker");
        info.UseShellExecute=false;info.RedirectStandardInput=true;info.RedirectStandardOutput=true;
        info.StandardOutputEncoding=new UTF8Encoding(false);
        info.CreateNoWindow=true;info.WorkingDirectory=Path.GetDirectoryName(file);
        info.EnvironmentVariables.Clear();
        foreach(var key in new[]{"APPDATA","LOCALAPPDATA","USERPROFILE","SystemRoot","TEMP","TMP"})
            info.EnvironmentVariables[key]=Environment.GetEnvironmentVariable(key);
        using (var proc=Process.Start(info)){
            var text=proc.StandardOutput.ReadToEndAsync();
            proc.StandardInput.WriteLine(choice==null?"{\"op\":\"picker\"}":json.Serialize(new{op="open_chat",provider="orchester",model=choice.model}));
            proc.StandardInput.Close();
            if(!proc.WaitForExit(choice==null?8000:45000)){proc.Kill();throw new TimeoutException();}
            if(proc.ExitCode!=0)throw new IOException();
            return json.Deserialize<Reply>(text.Result);
        }
    }
    public static List<ModelRow> Models() {
        var result=new List<ModelRow>();
        var r=Call(null);
        if(r.models!=null)foreach(var m in r.models){
            if(m!=null&&m.provider=="orchester"&&!String.IsNullOrWhiteSpace(m.label)&&
               Regex.IsMatch(m.model??"",@"^orchester-[\w.-]{1,120}$"))result.Add(m);
        }
        return result;
    }
}
internal sealed class Anchor {
    public Rectangle Button,Host;
    public IntPtr Window;
    public bool Menu;
    internal static Anchor Find(IntPtr hwnd) {
        var root=AutomationElement.FromHandle(hwnd);
        var bounds=root.Current.BoundingRectangle;
        var button=new PropertyCondition(AutomationElement.ControlTypeProperty,ControlType.Button);
        var list=root.FindAll(TreeScope.Descendants,button);
        var anchor=new Anchor{Window=hwnd,Host=Physical(bounds)};
        foreach(AutomationElement item in list){
            try {
                var b=item.Current.BoundingRectangle;
                if(b.IsEmpty || b.Width<50 || b.Width>750 || b.Height>120 || b.Bottom<bounds.Top+bounds.Height*.45) continue;
                var name=item.Current.Name??"";
                if(name.Length<=100 && Regex.IsMatch(name,@"^(GPT[- ][\d]|选择模型$|切换模型$|Select model$|Choose model$|Change model$)",RegexOptions.IgnoreCase)){
                    if(!item.Current.IsOffscreen && b.Bottom>anchor.Button.Bottom)anchor.Button=Physical(b);
                }
            }catch(ElementNotAvailableException){}
        }
        if(anchor.Button.IsEmpty)return null;
        var header=new OrCondition(new PropertyCondition(AutomationElement.NameProperty,"选择模型"),
            new PropertyCondition(AutomationElement.NameProperty,"Select model"),
            new PropertyCondition(AutomationElement.NameProperty,"Choose model"),
            new PropertyCondition(AutomationElement.NameProperty,"推荐模型集"));
        foreach(AutomationElement e in root.FindAll(TreeScope.Descendants,header)){
            var b=e.Current.BoundingRectangle;
            if(!b.IsEmpty&&b.Bottom<anchor.Button.Top&&b.Bottom>anchor.Button.Top-1000&&
               Math.Abs(b.Right-anchor.Button.Right)<900 && !e.Current.IsOffscreen){anchor.Menu=true;break;}
        }
        return anchor;
    }
    private static Rectangle Physical(System.Windows.Rect r) {return Rectangle.Round(new RectangleF((float)r.X,(float)r.Y,(float)r.Width,(float)r.Height));}
}

internal sealed class Floating : Form {
    public Floating() {
        FormBorderStyle=FormBorderStyle.None;StartPosition=FormStartPosition.Manual;
        ShowInTaskbar=false;TopMost=true;AutoScaleMode=AutoScaleMode.None;
        DoubleBuffered=true;
    }
    protected override bool ShowWithoutActivation { get{return true;} }
    protected override CreateParams CreateParams {
        get {var p=base.CreateParams;p.ExStyle|=0x80;p.ClassStyle|=0x20000;return p;}
    }
    public void Round(int radius){
        var rr=radius*2;var w=Width;var h=Height;
        using(var path=new GraphicsPath()){
            path.AddArc(0,0,rr,rr,180,90);path.AddArc(w-rr,0,rr,rr,270,90);
            path.AddArc(w-rr,h-rr,rr,rr,0,90);path.AddArc(0,h-rr,rr,rr,90,90);
            path.CloseFigure();var old=Region;Region=new Region(path);if(old!=null)old.Dispose();
        }
    }
}
internal sealed class Dock : ApplicationContext {
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    private readonly Floating chip=new Floating(), menu=new Floating();
    private readonly Timer timer=new Timer{Interval=240};
    private readonly Button show=new Button();
    private List<ModelRow> models=new List<ModelRow>();
    private DateTime lastLook=DateTime.MinValue,lastRefresh=DateTime.MinValue;
    private bool reading,locating,expanded,automatic,working,closing;
    private Anchor anchor;
    private float scale=1;
    private Color ink,muted,surface,fill,accent;
    private string fingerprint;
    private static readonly string owner=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),"WindowsApps","OpenAI.Codex_");
    private int px(int value){return (int)Math.Round(value*scale);}
    private Font Face(float size, bool bold=false){return new Font("Microsoft YaHei UI",size*scale,bold?FontStyle.Bold:FontStyle.Regular,GraphicsUnit.Pixel);}
    public static bool Official(IntPtr hwnd) {
        if(hwnd==IntPtr.Zero||IsIconic(hwnd))return false;
        uint pid;GetWindowThreadProcessId(hwnd,out pid);
        try{using(var proc=Process.GetProcessById((int)pid)){
            if(proc.ProcessName!="ChatGPT")return false;
            var path=proc.MainModule.FileName;
            return path.StartsWith(owner,StringComparison.OrdinalIgnoreCase)&&path.EndsWith(@"\app\ChatGPT.exe",StringComparison.OrdinalIgnoreCase);
        }}catch{return false;}
    }
    private void Colors(){
        bool dark=Convert.ToInt32(Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize","AppsUseLightTheme",1))==0;
        surface=dark?Color.FromArgb(42,42,43):Color.White;
        fill=dark?Color.FromArgb(57,58,61):Color.FromArgb(240,242,244);
        ink=dark?Color.WhiteSmoke:Color.FromArgb(28,30,34);
        muted=dark?Color.FromArgb(190,193,199):Color.FromArgb(97,102,108);
        accent=dark?Color.FromArgb(158,224,209):Color.FromArgb(23,100,85);
        menu.BackColor=surface;chip.BackColor=fill;
    }
    public Dock(bool demo){
        Colors();
        show.FlatStyle=FlatStyle.Flat;show.FlatAppearance.BorderSize=0;show.Dock=DockStyle.Fill;
        show.UseVisualStyleBackColor=false;show.ForeColor=ink;show.BackColor=fill;
        show.Cursor=Cursors.Hand;show.Text="我的模型  ⌄";show.AccessibleName="Orchester 自定义模型";
        show.Click+=delegate{if(expanded)Collapse();else Open(false);};
        chip.Controls.Add(show);
        menu.KeyPreview=true;
        menu.KeyDown+=(s,e)=>{if(e.KeyCode==Keys.Escape)Collapse();};
        menu.Deactivate+=delegate{if(!automatic && !chip.Bounds.Contains(Cursor.Position))Collapse();};
        if(!demo){timer.Tick+=Tick;timer.Start();}
    }
    private void Collapse(){expanded=false;automatic=false;menu.Hide();}
    private void Off(){Collapse();chip.Hide();anchor=null;}
    private async void Tick(object sender,EventArgs e) {
        if(closing)return;
        var fg=GetForegroundWindow();
        if(fg==chip.Handle||fg==menu.Handle){
            if(anchor==null || !Official(anchor.Window)){Off();return;}
            if(!reading&&!working&&(DateTime.UtcNow-lastRefresh).TotalSeconds>4){
                reading=true;lastRefresh=DateTime.UtcNow;
                try{SetModels(await Task.Run(()=>Picker.Models()));}catch{Off();}finally{reading=false;}
            }
            return;
        }
        if(!Official(fg)){Off();return;}
        if(anchor!=null && anchor.Window!=fg)Off();
        var now=DateTime.UtcNow;
        if(!reading && (now-lastRefresh).TotalSeconds>5){
            lastRefresh=now;reading=true;
            try{SetModels(await Task.Run(()=>Picker.Models()));}catch{SetModels(new List<ModelRow>());}
            finally{reading=false;}
        }
        if(locating || (now-lastLook).TotalMilliseconds<620 || GetForegroundWindow()!=fg)return;
        locating=true;lastLook=now;
        try{
            Anchor spot=await Task.Run(()=>Anchor.Find(fg));
            if(closing||GetForegroundWindow()!=fg)return;
            if(spot==null||models.Count==0){Off();return;}
            bool wasOpen=anchor!=null&&anchor.Menu;
            anchor=spot;scale=Math.Max(1f,GetDpiForWindow(fg)/96f);
            var rect=new Rectangle(spot.Button.Left-px(106),spot.Button.Top+(spot.Button.Height-px(31))/2,px(100),px(31));
            if(rect.Left<spot.Host.Left+px(12)){Off();return;}
            if(chip.Bounds!=rect){
                chip.Bounds=rect;chip.Round(px(15));show.Font=Face(13);
                if(expanded)Place();
            }
            if(!chip.Visible)chip.Show();
            if(spot.Menu && !wasOpen && !expanded)Open(true);
            if(!spot.Menu && automatic)Collapse();
        }catch{Off();}finally{locating=false;}
    }
    private void SetModels(List<ModelRow> next){
        var id=new JavaScriptSerializer().Serialize(next);
        if(id==fingerprint)return;
        fingerprint=id;models=next;if(models.Count==0){Off();return;}
        if(expanded&&!working)BuildMenu();
    }
    private void Open(bool fromHost){
        if(anchor==null||models.Count==0)return;
        automatic=fromHost;expanded=true;BuildMenu();menu.Show();
        if(!automatic)menu.Activate();
    }
    private void Place(){
        if(anchor==null)return;
        var area=Screen.FromRectangle(anchor.Button).WorkingArea;
        int x=chip.Right-menu.Width;
        if(automatic){
            int left=anchor.Button.Right-px(400)-menu.Width;
            x=left>=area.Left+8?left:anchor.Button.Right+px(12);
        }
        x=Math.Max(area.Left+6,Math.Min(area.Right-menu.Width-6,x));
        int y=Math.Max(area.Top+6,anchor.Button.Top-menu.Height-px(9));
        menu.Location=new Point(x,y);
    }
    private Label Caption(Control parent,string text,int x,int y,int w,int h,bool bold) {
        var label=new Label { Bounds=new Rectangle(px(x),px(y),px(w),px(h)),Text=text,
            TextAlign=ContentAlignment.MiddleLeft,Font=Face(bold?14:12,bold),ForeColor=bold?ink:muted,
            BackColor=Color.Transparent,AutoEllipsis=true,UseMnemonic=false };
        parent.Controls.Add(label);return label;
    }
    private void BuildMenu(){
        Colors();menu.SuspendLayout();
        while(menu.Controls.Count>0)menu.Controls[0].Dispose();
        int count=Math.Min(6,models.Count),height=104+count*54;
        menu.ClientSize=new Size(px(316),px(height));menu.Round(px(16));Place();
        Caption(menu,"我的模型",17,6,138,32,true);
        Caption(menu,"Orchester",184,6,86,32,false).ForeColor=accent;
        var x=new Button{Bounds=new Rectangle(px(272),px(5),px(37),px(32)),Text="×",Font=Face(19),
            ForeColor=muted,FlatStyle=FlatStyle.Flat,AccessibleName="关闭",Cursor=Cursors.Hand};
        x.FlatAppearance.BorderSize=0;x.Click+=delegate{Collapse();};menu.Controls.Add(x);
        var list=new Panel{Bounds=new Rectangle(px(7),px(41),px(302),px(count*54)),AutoScroll=true};
        menu.Controls.Add(list);int i=0;
        foreach(var item in models){
            var m=item;
            var button=new Button{FlatStyle=FlatStyle.Flat,TextAlign=ContentAlignment.MiddleLeft,UseMnemonic=false,
                AccessibleName=m.label,Bounds=new Rectangle(0,px(i++*54),px(models.Count>6?280:300),px(53)),
                Font=Face(14),BackColor=surface,Enabled=m.available&&!working,Cursor=Cursors.Hand};
            button.FlatAppearance.BorderSize=0;button.FlatAppearance.MouseOverBackColor=fill;
            button.Paint+=delegate(object s,PaintEventArgs e){
                var f=TextFormatFlags.SingleLine|TextFormatFlags.EndEllipsis|TextFormatFlags.NoPrefix;
                TextRenderer.DrawText(e.Graphics,m.label,button.Font,new Rectangle(px(10),px(5),button.Width-px(26),px(24)),button.Enabled?ink:muted,f);
                using(var small=Face(12))TextRenderer.DrawText(e.Graphics,m.available?m.detail:"暂时不可用",small,new Rectangle(px(10),px(28),button.Width-px(26),px(23)),muted,f);
            };
            button.Click+=delegate{Launch(m);};list.Controls.Add(button);
        }
        Caption(menu,"选择后新建独立只读对话，不发送当前内容。",16,height-59,289,27,false);
        var footer=Caption(menu,working?"正在创建对话…":"官方 GPT 仍从原菜单直连",16,height-34,284,23,false);
        footer.Name="state";footer.ForeColor=accent;
        menu.ResumeLayout();
    }
    private async void Launch(ModelRow m){
        if(working||!m.available)return;
        working=true;automatic=false;
        foreach(Control c in menu.Controls)if(c is Panel)c.Enabled=false;
        menu.Controls["state"].Text="正在创建对话…";
        bool ok=false;
        try{ok=(await Task.Run(()=>Picker.Call(m))).opened;}catch{}finally{working=false;}
        if(ok){Collapse();chip.Hide();}else if(expanded){
            BuildMenu();menu.Controls["state"].Text="未打开，请检查 Orchester 模型授权。";
        }
        lastRefresh=DateTime.MinValue;
    }
    internal static void MainEntry(string[] args){
        SetProcessDpiAwarenessContext(new IntPtr(-4));
        Application.EnableVisualStyles();Application.SetCompatibleTextRenderingDefault(false);
        if(args.Length==2 && args[0]=="--inspect"){
            var lines=new List<string>();
            foreach(var p in Process.GetProcessesByName("ChatGPT")){
                if(!Official(p.MainWindowHandle))continue;
                var spot=Anchor.Find(p.MainWindowHandle);
                lines.Add(spot==null?"No model control":"Model anchor "+spot.Button);
            }
            lines.Add("Active custom models "+Picker.Models().Count);
            File.WriteAllLines(args[1],lines);
            return;
        }
        if(args.Length==2 && args[0]=="--preview"){
            var demo=new Dock(true);
            demo.anchor=new Anchor{Button=new Rectangle(700,700,175,40)};
            demo.SetModels(Picker.Models());
            if(demo.models.Count==0)throw new InvalidOperationException("Empty catalog");
            demo.BuildMenu();demo.menu.Show();Application.DoEvents();
            using(var bitmap=new Bitmap(demo.menu.Width,demo.menu.Height)){
                demo.menu.DrawToBitmap(bitmap,demo.menu.ClientRectangle);
                bitmap.Save(args[1],System.Drawing.Imaging.ImageFormat.Png);
            }
            demo.menu.Dispose();demo.chip.Dispose();return;
        }
        bool start;
        using(var instance=new System.Threading.Mutex(true,@"Local\Orchester.ChatGPT.ModelDock.v1",out start)){
            if(!start)return;
            var dock=new Dock(false);Application.Run(dock);
            dock.closing=true;dock.timer.Dispose();dock.chip.Dispose();dock.menu.Dispose();
        }
    }
    [STAThread] static void Main(string[] args){ MainEntry(args); }
}
