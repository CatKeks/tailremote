// Native anti-aliased GDI+ vector rendering; no external libraries, fonts or
// raster icon assets. Original icon geometry resides in studio_ui_core::icons.

use crate::win32_sys::HDC;
use std::ffi::c_void;
use std::ptr;
use studio_ui_core::icons::{Icon,PathOp};
use studio_ui_core::theme::Rgb;

type Gp= *mut c_void;
type Status=i32;
const OK:Status=0;
#[repr(C)]
struct StartupInput {
    version:u32,
    callback:*mut c_void,
    suppress_background_thread:i32,
    suppress_external_codecs:i32,
}
#[link(name="gdiplus")]
extern "system" {
    fn GdiplusStartup(token:*mut usize,input:*const StartupInput,output:*mut c_void)->Status;
    fn GdiplusShutdown(token:usize);
    fn GdipCreateFromHDC(hdc:HDC,graphics:*mut Gp)->Status;
    fn GdipDeleteGraphics(graphics:Gp)->Status;
    fn GdipSetSmoothingMode(graphics:Gp,mode:i32)->Status;
    fn GdipSetPixelOffsetMode(graphics:Gp,mode:i32)->Status;
    fn GdipCreatePath(fill_mode:i32,path:*mut Gp)->Status;
    fn GdipDeletePath(path:Gp)->Status;
    fn GdipStartPathFigure(path:Gp)->Status;
    fn GdipClosePathFigure(path:Gp)->Status;
    fn GdipAddPathLine(path:Gp,x1:f32,y1:f32,x2:f32,y2:f32)->Status;
    fn GdipAddPathBezier(path:Gp,x1:f32,y1:f32,x2:f32,y2:f32,x3:f32,y3:f32,x4:f32,y4:f32)->Status;
    fn GdipCreatePen1(color:u32,width:f32,unit:i32,pen:*mut Gp)->Status;
    fn GdipSetPenStartCap(pen:Gp,cap:i32)->Status;
    fn GdipSetPenEndCap(pen:Gp,cap:i32)->Status;
    fn GdipSetPenLineJoin(pen:Gp,join:i32)->Status;
    fn GdipDeletePen(pen:Gp)->Status;
    fn GdipDrawPath(graphics:Gp,pen:Gp,path:Gp)->Status;
    fn GdipCreateSolidFill(color:u32,brush:*mut Gp)->Status;
    fn GdipFillPath(graphics:Gp,brush:Gp,path:Gp)->Status;
    fn GdipDeleteBrush(brush:Gp)->Status;
}

/// Started before creation of any windows; drops after all GDI+ objects have
/// been released. Failure is explicit rather than silently reverting to rough
/// bitmap icons.
pub struct GraphicsLifetime(usize);
impl GraphicsLifetime {
    pub fn start()->Result<Self,String> {
        let input=StartupInput{version:1,callback:ptr::null_mut(),
            suppress_background_thread:0,suppress_external_codecs:1};
        let mut token=0usize;
        let status=unsafe{GdiplusStartup(&mut token,&input,ptr::null_mut())};
        if status!=OK || token==0 {Err(format!("GDI+ startup failed ({status})"))}
        else {Ok(Self(token))}
    }
}
impl Drop for GraphicsLifetime {
    fn drop(&mut self) {unsafe{GdiplusShutdown(self.0);}}
}

pub fn draw_icon(hdc:HDC,cx:i32,cy:i32,size:i32,icon:Icon,color:Rgb) {
    if hdc.is_null() || size<=0 {return;}
    let g=icon.glyph();
    let scale=size as f32/24.;
    let dx=cx as f32-size as f32/2.;
    let dy=cy as f32-size as f32/2.;
    let coord=|x:f32,y:f32| (dx+x*scale,dy+y*scale);
    let argb=0xff000000|(color.0 as u32)<<16|(color.1 as u32)<<8|color.2 as u32;
    unsafe {
        let mut graphics=ptr::null_mut();
        if GdipCreateFromHDC(hdc,&mut graphics)!=OK || graphics.is_null() {return;}
        GdipSetSmoothingMode(graphics,4); // AntiAlias
        GdipSetPixelOffsetMode(graphics,4); // Half pixel
        let mut path=ptr::null_mut();
        if GdipCreatePath(0,&mut path)==OK && !path.is_null() {
            let mut last=(0.,0.);
            let mut first=last;
            for &op in g.path {
                match op {
                    PathOp::Move(x,y)=>{
                        GdipStartPathFigure(path);
                        last=coord(x,y);
                        first=last;
                    }
                    PathOp::Line(x,y)=>{
                        let end=coord(x,y);
                        GdipAddPathLine(path,last.0,last.1,end.0,end.1);
                        last=end;
                    }
                    PathOp::Curve(x1,y1,x2,y2,x,y)=>{
                        let a=coord(x1,y1);
                        let b=coord(x2,y2);
                        let end=coord(x,y);
                        GdipAddPathBezier(path,last.0,last.1,a.0,a.1,b.0,b.1,end.0,end.1);
                        last=end;
                    }
                    PathOp::Close=>{GdipClosePathFigure(path);last=first;}
                }
            }
            if g.fill {
                let mut brush=ptr::null_mut();
                if GdipCreateSolidFill(argb,&mut brush)==OK && !brush.is_null() {
                    GdipFillPath(graphics,brush,path);
                    GdipDeleteBrush(brush);
                }
            } else {
                let mut pen=ptr::null_mut();
                if GdipCreatePen1(argb,(g.stroke*scale).max(1.15),2,&mut pen)==OK && !pen.is_null() {
                    GdipSetPenStartCap(pen,2); // Round
                    GdipSetPenEndCap(pen,2);
                    GdipSetPenLineJoin(pen,2); // Round
                    GdipDrawPath(graphics,pen,path);
                    GdipDeletePen(pen);
                }
            }
            GdipDeletePath(path);
        }
        GdipDeleteGraphics(graphics);
    }
}
