// Per-user companion for the Windows ChatGPT client. No window injection,
// key hooks, transcript access, account credentials or inference proxy.
using System;

using System.Text;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Media.Animation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Threading;
using System.Linq;
using Rectangle = System.Drawing.Rectangle;
using Screen = System.Windows.Forms.Screen;
using System.Windows.Automation;
using System.Threading.Tasks;
using System.Diagnostics;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.IO;
using System.Web.Script.Serialization;
using Microsoft.Win32;

// Design units are measured from a 40 px tall composer button. WPF's
// monitor transform is compensated once, at the surface boundary.
internal sealed class SelectionView {
    public const int Shadow=22, Width=358, Inset=7, Heading=40, Row=40;
    public const string Title="选择模型";
    private readonly SolidColorBrush ink,muted,paper,edge,hover;
    private static readonly SolidColorBrush Hit=ColorBrush(1,0,0,0);
    private static readonly FontFamily Face=new FontFamily("Segoe UI, Microsoft YaHei UI");
    private static readonly ControlTemplate Chrome=(ControlTemplate)System.Windows.Markup.XamlReader.Parse(
        "<ControlTemplate xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" TargetType=\"Button\">"+
        "<Border Background=\"{TemplateBinding Background}\" CornerRadius=\"16\">"+
        "<ContentPresenter VerticalAlignment=\"Center\" HorizontalAlignment=\"Stretch\"/></Border></ControlTemplate>");
    private readonly List<Button> rows=new List<Button>();
    private int cursor=-1;
    private ScrollViewer scroll;
    private Border thumb;
    private Button trigger;
    private TextBlock heading;
    public int Height {get;private set;}
    public Border Frame {get;private set;}
    public bool Dark { get;private set;}
    public SelectionView(bool dark){
        Dark=dark;
        ink=dark?ColorBrush(255,238,238,239):ColorBrush(255,26,28,31);
        muted=dark?ColorBrush(255,166,166,169):ColorBrush(255,143,144,145);
        paper=dark?ColorBrush(255,39,39,40):Brushes.White;
        edge=dark?ColorBrush(255,68,68,70):ColorBrush(255,221,221,222);
        hover=dark?ColorBrush(255,60,60,63):ColorBrush(255,241,241,242);
    }
    private static SolidColorBrush ColorBrush(byte a,byte r,byte g,byte b){
        var brush=new SolidColorBrush(Color.FromArgb(a,r,g,b));brush.Freeze();return brush;
    }
    private TextBlock Label(string label,Brush color,double size,int indent){
        var text=new TextBlock{Text=label,FontFamily=Face,FontSize=size,FontWeight=FontWeights.Normal,
            Foreground=color,VerticalAlignment=VerticalAlignment.Center,TextTrimming=TextTrimming.CharacterEllipsis,
            TextWrapping=TextWrapping.NoWrap,Margin=new Thickness(indent,0,indent,0)};
        TextOptions.SetTextRenderingMode(text,TextRenderingMode.Grayscale);
        TextOptions.SetTextFormattingMode(text,TextFormattingMode.Ideal);
        return text;
    }
    private Button Item(string text,bool enabled,Action select,string hint){
        var b=new Button{Template=Chrome,Height=Row,Padding=new Thickness(0),FocusVisualStyle=null,
            Background=Hit,IsEnabled=enabled,Cursor=enabled?Cursors.Hand:Cursors.Arrow,
            Content=Label(text,enabled?ink:muted,17.5,12),ToolTip=hint};
        AutomationProperties.SetName(b,text);AutomationProperties.SetHelpText(b,hint);
        ToolTipService.SetInitialShowDelay(b,760);ToolTipService.SetShowOnDisabled(b,true);
        b.Click+=delegate{select();};
        return b;
    }
    public Button Trigger(Action toggle){
        trigger=Item("我的模型",true,toggle,"选择模型并新建独立只读对话");
        trigger.Width=94;trigger.Focusable=false;
        var label=(TextBlock)trigger.Content;
        label.TextAlignment=TextAlignment.Center;
        label.Margin=new Thickness(4,0,4,0);
        trigger.MouseEnter+=delegate{trigger.Background=hover;};
        trigger.MouseLeave+=delegate{trigger.Background=Hit;};
        return trigger;
    }
    public void Active(bool active){
        if(trigger!=null)trigger.Background=active||trigger.IsMouseOver?hover:Hit;
    }
    public void Status(string text){if(heading!=null)heading.Text=text;}
    public void Build(List<ModelRow> models,Action<ModelRow> launch,bool busy,int visible){
        int count=Math.Min(visible,models.Count);
        Height=Heading+Row*count+Inset;
        rows.Clear();cursor=-1;
        var grid=new Grid{Width=Width+Shadow*2,Height=Height+Shadow*2};
        var layer=new Border{CornerRadius=new CornerRadius(20),Margin=new Thickness(Shadow),
            Background=paper,BorderBrush=edge,BorderThickness=new Thickness(1)};
        layer.Effect=new System.Windows.Media.Effects.DropShadowEffect{
            Color=Colors.Black,Opacity=Dark ? .32 : .11,Direction=270,ShadowDepth=4,BlurRadius=18};
        grid.Children.Add(layer);
        var content=new DockPanel{Margin=new Thickness(Shadow+Inset,Shadow,Shadow+Inset,Shadow+Inset)};
        heading=Label(busy?"正在新建对话…":Title,muted,17,12);
        var header=new Border{Height=Heading,Child=heading};
        DockPanel.SetDock(header,System.Windows.Controls.Dock.Top);content.Children.Add(header);
        var list=new StackPanel();
        foreach(var model in models) {
            ModelRow m=model;
            string label=m.label;
            if(models.Count(other=>other.label==m.label)>1 && !String.IsNullOrEmpty(m.detail))label=m.detail;
            string hint=(m.available?"新建独立只读对话":"暂时不可用")+
                (String.IsNullOrEmpty(m.detail)?"":"\n"+m.detail);
            var item=Item(label,m.available&&!busy,()=>launch(m),hint);
            int index=rows.Count;
            item.MouseEnter+=delegate{if(item.IsEnabled)Highlight(index,false);};
            item.MouseLeave+=delegate{if(cursor==index)Highlight(-1,false);};
            list.Children.Add(item);rows.Add(item);
        }
        scroll=new ScrollViewer{Content=list,Focusable=false,VerticalScrollBarVisibility=ScrollBarVisibility.Hidden,
            HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled};
        if(count<models.Count){
            thumb=new Border{CornerRadius=new CornerRadius(6),Background=muted,Opacity=.53,Width=10,
                IsHitTestVisible=false,HorizontalAlignment=HorizontalAlignment.Right,VerticalAlignment=VerticalAlignment.Top};
            scroll.Margin=new Thickness(0,0,14,0);
            scroll.ScrollChanged+=delegate{PositionThumb();};
            grid.Children.Add(thumb);
        }else thumb=null;
        content.Children.Add(scroll);grid.Children.Add(content);
        Frame=new Border{Width=grid.Width,Height=grid.Height,Child=grid};
    }
    private void PositionThumb(){
        if(thumb==null || scroll.ExtentHeight<=0)return;
        double track=Height-Heading-Inset;
        thumb.Height=Math.Max(22,track*scroll.ViewportHeight/scroll.ExtentHeight);
        thumb.Margin=new Thickness(0,Shadow+Heading+(track-thumb.Height)*scroll.VerticalOffset/
            Math.Max(1,scroll.ScrollableHeight),Shadow+6,0);
    }
    public void Highlight(int index,bool keyboard) {
        if(cursor>=0)rows[cursor].Background=Hit;
        cursor=index;
        if(index<0)return;
        var button=rows[index];button.Background=hover;
        if(keyboard){button.Focus();button.BringIntoView();}
    }
    public void KeyPress(KeyEventArgs e){
        bool down=e.Key==Key.Down || e.Key==Key.Home || e.Key==Key.Tab && Keyboard.Modifiers!=ModifierKeys.Shift;
        if(e.Key==Key.Enter || e.Key==Key.Space){
            if(cursor>=0 && rows[cursor].IsEnabled)
                rows[cursor].RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            e.Handled=true;return;
        }
        if(!down && e.Key!=Key.Up && e.Key!=Key.End && e.Key!=Key.Tab)return;
        int at=cursor;
        if(e.Key==Key.Home)at=-1;
        if(e.Key==Key.End || (at<0&&!down))at=0;
        e.Handled=true;
        for(int n=0;n<rows.Count;n++){
            at=(at+(down?1:-1)+rows.Count)%rows.Count;
            if(rows[at].IsEnabled){Highlight(at,true);break;}
        }
    }
}
