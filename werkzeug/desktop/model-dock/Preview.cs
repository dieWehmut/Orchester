using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Rectangle = System.Drawing.Rectangle;

internal static class Preview {
    public static void Save(string file,List<ModelRow> models,bool dark,bool hover) {
        if(models.Count==0)throw new InvalidOperationException("Empty catalog");
        var view=new SelectionView(dark);
        view.Build(models,delegate{},false,10);
        var button=view.Trigger(delegate{});
        if(hover)view.Highlight(0,false);
        var stage=new Canvas{Width=view.Frame.Width+32,Height=view.Frame.Height+80,
            Background=dark?new SolidColorBrush(Color.FromRgb(24,24,24)):Brushes.White};
        stage.Children.Add(view.Frame);
        Canvas.SetLeft(view.Frame,16);Canvas.SetTop(view.Frame,4);
        stage.Children.Add(button);
        Canvas.SetLeft(button,stage.Width-SelectionView.Shadow-16-button.Width);
        Canvas.SetTop(button,4+view.Frame.Height-SelectionView.Shadow+8);
        var size=new Size(stage.Width,stage.Height);
        stage.Measure(size);stage.Arrange(new Rect(size));stage.UpdateLayout();
        var target=new RenderTargetBitmap((int)size.Width,(int)size.Height,96,96,PixelFormats.Pbgra32);
        target.Render(stage);
        var encoder=new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(target));
        using(var output=File.Create(file))encoder.Save(output);
    }
    private static void Require(bool condition,string message){
        if(!condition)throw new Exception(message);
    }
    [System.Runtime.InteropServices.DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hwnd,out Rectangle box);
    public static void Test(string file) {
        var lines=new List<string>();
        foreach(int h in new[]{28,32,40,50,60,80}){
            var a=new Anchor{Button=new Rectangle(1360,1270,4*h,h),Popup=new Rectangle(1160,510,358,450)};
            var area=new Rectangle(0,0,2400,1500);
            var normal=Dock.Position(a,area,false,127);
            var side=Dock.Position(a,area,true,127);
            Require(a.Button.Top==a.ChipBounds.Top && a.Button.Height==a.ChipBounds.Height,"button mismatch");
            normal.Inflate(-a.Pixels(SelectionView.Shadow),-a.Pixels(SelectionView.Shadow));
            Require(a.ChipBounds.Right<a.Button.Left && !a.Button.IntersectsWith(normal),"overlap");
            Require(side.Right-a.Pixels(SelectionView.Shadow)<a.Popup.Left,"popup overlap");
            Require(Dock.Position(a,new Rectangle(1080,0,540,1490),true,127).IsEmpty,"narrow screen");
            lines.Add("Matched "+h+" px, custom width "+a.ChipBounds.Width);
        }
        var rows=Enumerable.Range(0,18).Select(i=>new ModelRow{label="Model "+i,available=i!=0}).ToList();
        var view=new SelectionView(false);
        bool clicked=false;
        var trigger=view.Trigger(delegate{clicked=true;});
        trigger.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
        Require(clicked && trigger.Height==40,"trigger");
        view.Build(rows,delegate{},false,10);
        Require(view.Height==447,"scroll boundary");
        view.Build(rows.Take(2).ToList(),delegate{},false,10);
        Require(view.Height==127,"rebuild");
        lines.Add("Trigger, catalog refresh, scrolling and placement passed");
        var window=new Surface(true){Opacity=0};
        foreach(int height in new[]{40,63,32}){
            var box=new Rectangle(123,137,(int)Math.Round(94.0*height/40),height);
            window.Present(trigger,box,false);
            window.UpdateLayout();
            Rectangle r;
            Require(GetWindowRect(window.Hwnd,out r),"no live bounds");
            var actual=Rectangle.FromLTRB(r.X,r.Y,r.Width,r.Height);
            lines.Add("Native expected "+box+" measured "+actual);
            File.WriteAllLines(file,lines);
            Require(actual==box && Math.Abs(trigger.ActualWidth-94)<1,"live button size mismatch");
        }
        window.Hide();
        lines.Add("Native surface matched all zoom levels");
        File.WriteAllLines(file,lines);
    }
}
