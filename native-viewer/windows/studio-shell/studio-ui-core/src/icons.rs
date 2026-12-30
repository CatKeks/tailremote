// Original Studio icon geometry, authored for this project; GNU AGPL-3.0
// (see repository root LICENSE). No third-party artwork or icon font.
// All glyphs share a 24×24 optical grid with rounded 1.8-unit strokes.
// Paths are resolution-independent and may be reused by native frontends.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Mic, MicOff, Camera, CameraOff, Screen, Share, Mixer, Invite, Leave,
    Headphones, Speaker, SpeakerOff, ChevronDown, ChevronUp, Close, Check,
    PopOut, Fullscreen, ExitFullscreen,
}

#[derive(Clone, Copy, Debug)]
pub enum PathOp {
    Move(f32,f32), Line(f32,f32), Curve(f32,f32,f32,f32,f32,f32), Close,
}

const fn m(x:f32,y:f32)->PathOp { PathOp::Move(x,y) }
const fn l(x:f32,y:f32)->PathOp { PathOp::Line(x,y) }
const fn c(x1:f32,y1:f32,x2:f32,y2:f32,x:f32,y:f32)->PathOp { PathOp::Curve(x1,y1,x2,y2,x,y) }
const Z:PathOp=PathOp::Close;

pub struct Glyph {
    pub path:&'static [PathOp],
    pub fill:bool,
    pub stroke:f32,
}

impl Icon {
    pub fn glyph(self)->Glyph {
        let path:&'static [PathOp]=match self {
            Self::Mic=>const { &[
                m(9.,5.5),c(9.,3.84,10.34,2.5,12.,2.5),c(13.66,2.5,15.,3.84,15.,5.5),
                l(15.,11.5),c(15.,13.16,13.66,14.5,12.,14.5),c(10.34,14.5,9.,13.16,9.,11.5),Z,
                m(5.5,10.),l(5.5,11.5),c(5.5,15.09,8.41,18.,12.,18.),c(15.59,18.,18.5,15.09,18.5,11.5),l(18.5,10.),
                m(12.,18.),l(12.,21.5),m(8.5,21.5),l(15.5,21.5),
            ] },
            Self::MicOff=>const { &[
                m(9.,5.5),c(9.,3.84,10.34,2.5,12.,2.5),c(13.66,2.5,15.,3.84,15.,5.5),l(15.,10.3),
                m(9.,11.5),c(9.,13.16,10.34,14.5,12.,14.5),
                m(5.5,10.),l(5.5,11.5),c(5.5,15.09,8.41,18.,12.,18.),c(13.39,18.,14.68,17.57,15.75,16.82),
                m(17.9,14.25),c(18.3,13.4,18.5,12.5,18.5,11.5),l(18.5,10.),
                m(12.,18.),l(12.,21.5),m(8.5,21.5),l(15.5,21.5),m(3.,3.),l(21.,21.),
            ] },
            Self::Camera=>const { &[
                m(4.5,5.5),l(13.5,5.5),c(14.6,5.5,15.5,6.4,15.5,7.5),l(15.5,16.5),
                c(15.5,17.6,14.6,18.5,13.5,18.5),l(4.5,18.5),c(3.4,18.5,2.5,17.6,2.5,16.5),
                l(2.5,7.5),c(2.5,6.4,3.4,5.5,4.5,5.5),Z,
                m(15.5,10.),l(21.5,6.8),l(21.5,17.2),l(15.5,14.),
            ] },
            Self::CameraOff=>const { &[
                m(6.,5.5),l(13.5,5.5),c(14.6,5.5,15.5,6.4,15.5,7.5),l(15.5,11.),
                m(15.5,10.),l(21.5,6.8),l(21.5,15.5),
                m(2.5,8.5),l(2.5,16.5),c(2.5,17.6,3.4,18.5,4.5,18.5),l(13.5,18.5),c(14.6,18.5,15.5,17.6,15.5,16.5),
                m(3.,3.),l(21.,21.),
            ] },
            Self::Screen=>const { &[
                m(4.5,4.),l(19.5,4.),c(20.6,4.,21.5,4.9,21.5,6.),l(21.5,16.),
                c(21.5,17.1,20.6,18.,19.5,18.),l(4.5,18.),c(3.4,18.,2.5,17.1,2.5,16.),
                l(2.5,6.),c(2.5,4.9,3.4,4.,4.5,4.),Z,
                m(12.,18.),l(12.,21.),m(8.,21.),l(16.,21.),
            ] },
            Self::Share=>const { &[
                m(6.,5.),l(18.,5.),c(19.93,5.,21.5,6.57,21.5,8.5),l(21.5,17.5),
                c(21.5,19.43,19.93,21.,18.,21.),l(6.,21.),c(4.07,21.,2.5,19.43,2.5,17.5),
                l(2.5,8.5),c(2.5,6.57,4.07,5.,6.,5.),Z,
                m(12.,16.8),l(12.,9.),m(8.6,12.4),l(12.,9.),l(15.4,12.4),
            ] },
            Self::Mixer=>const { &[
                m(5.,3.),l(5.,8.),m(5.,12.5),l(5.,21.),m(5.,8.),c(6.24,8.,7.25,9.01,7.25,10.25),
                c(7.25,11.49,6.24,12.5,5.,12.5),c(3.76,12.5,2.75,11.49,2.75,10.25),c(2.75,9.01,3.76,8.,5.,8.),Z,
                m(12.,3.),l(12.,13.5),m(12.,18.),l(12.,21.),m(12.,13.5),c(13.24,13.5,14.25,14.51,14.25,15.75),
                c(14.25,16.99,13.24,18.,12.,18.),c(10.76,18.,9.75,16.99,9.75,15.75),c(9.75,14.51,10.76,13.5,12.,13.5),Z,
                m(19.,3.),l(19.,6.),m(19.,10.5),l(19.,21.),m(19.,6.),c(20.24,6.,21.25,7.01,21.25,8.25),
                c(21.25,9.49,20.24,10.5,19.,10.5),c(17.76,10.5,16.75,9.49,16.75,8.25),c(16.75,7.01,17.76,6.,19.,6.),Z,
            ] },
            Self::Invite=>const { &[
                m(9.,3.2),c(10.93,3.2,12.5,4.77,12.5,6.7),c(12.5,8.63,10.93,10.2,9.,10.2),
                c(7.07,10.2,5.5,8.63,5.5,6.7),c(5.5,4.77,7.07,3.2,9.,3.2),Z,
                m(2.5,20.6),l(2.5,18.6),c(2.5,15.56,4.96,13.1,8.,13.1),l(10.,13.1),
                c(13.04,13.1,15.5,15.56,15.5,18.6),l(15.5,20.6),
                m(18.5,6.5),l(18.5,13.5),m(15.,10.),l(22.,10.),
            ] },
            Self::Leave=>const { &[
                // A softened handset silhouette is the one filled glyph.
                m(2.2,13.6),c(2.2,9.,6.6,6.8,12.,6.8),c(17.4,6.8,21.8,9.,21.8,13.6),
                l(21.8,15.4),c(21.8,16.4,21.,17.2,20.,17.2),l(17.3,17.2),
                c(16.3,17.2,15.5,16.4,15.5,15.4),l(15.5,13.1),
                c(13.25,12.25,10.75,12.25,8.5,13.1),l(8.5,15.4),c(8.5,16.4,7.7,17.2,6.7,17.2),
                l(4.,17.2),c(3.,17.2,2.2,16.4,2.2,15.4),Z,
            ] },
            Self::Headphones=>const { &[
                m(3.5,13.5),l(3.5,11.),c(3.5,6.31,7.31,2.5,12.,2.5),c(16.69,2.5,20.5,6.31,20.5,11.),l(20.5,13.5),
                m(3.5,12.5),l(6.5,12.5),c(7.33,12.5,8.,13.17,8.,14.),l(8.,18.5),c(8.,19.33,7.33,20.,6.5,20.),
                l(5.5,20.),c(4.4,20.,3.5,19.1,3.5,18.),Z,
                m(20.5,12.5),l(17.5,12.5),c(16.67,12.5,16.,13.17,16.,14.),l(16.,18.5),
                c(16.,19.33,16.67,20.,17.5,20.),l(18.5,20.),c(19.6,20.,20.5,19.1,20.5,18.),Z,
            ] },
            Self::Speaker=>const { &[
                m(3.,9.),l(7.5,9.),l(12.,5.),l(12.,19.),l(7.5,15.),l(3.,15.),Z,
                m(15.5,8.7),c(17.45,10.4,17.45,13.6,15.5,15.3),
                m(18.5,5.8),c(22.5,9.,22.5,15.,18.5,18.2),
            ] },
            Self::SpeakerOff=>const { &[
                m(3.,9.),l(7.5,9.),l(12.,5.),l(12.,19.),l(7.5,15.),l(3.,15.),Z,
                m(16.,9.),l(21.,14.),m(21.,9.),l(16.,14.),
            ] },
            Self::ChevronDown=>const { &[m(4.5,8.),l(12.,15.5),l(19.5,8.)] },
            Self::ChevronUp=>const { &[m(4.5,16.),l(12.,8.5),l(19.5,16.)] },
            Self::Close=>const { &[m(6.,6.),l(18.,18.),m(18.,6.),l(6.,18.)] },
            Self::Check=>const { &[m(4.,12.8),l(9.4,18.),l(20.,6.)] },
            Self::PopOut=>const { &[
                m(13.,3.),l(21.,3.),l(21.,11.),m(21.,3.),l(10.5,13.5),
                m(9.,4.5),l(5.,4.5),c(3.9,4.5,3.,5.4,3.,6.5),l(3.,19.),
                c(3.,20.1,3.9,21.,5.,21.),l(17.5,21.),c(18.6,21.,19.5,20.1,19.5,19.),l(19.5,15.),
            ] },
            Self::Fullscreen=>const { &[
                m(3.5,9.),l(3.5,3.5),l(9.,3.5),m(15.,3.5),l(20.5,3.5),l(20.5,9.),
                m(20.5,15.),l(20.5,20.5),l(15.,20.5),m(9.,20.5),l(3.5,20.5),l(3.5,15.),
            ] },
            Self::ExitFullscreen=>const { &[
                m(3.5,9.),l(9.,9.),l(9.,3.5),m(15.,3.5),l(15.,9.),l(20.5,9.),
                m(20.5,15.),l(15.,15.),l(15.,20.5),m(9.,20.5),l(9.,15.),l(3.5,15.),
            ] },
        };
        Glyph {path,fill:self==Self::Leave,stroke:if matches!(self,Self::ChevronUp|Self::ChevronDown|Self::Check){2.2}else{1.8}}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_vectors_are_nonempty_bounded_and_well_formed() {
        let icons=[Icon::Mic,Icon::MicOff,Icon::Camera,Icon::CameraOff,Icon::Screen,
            Icon::Share,Icon::Mixer,Icon::Invite,Icon::Leave,Icon::Headphones,
            Icon::Speaker,Icon::SpeakerOff,Icon::ChevronDown,Icon::ChevronUp,
            Icon::Close,Icon::Check,Icon::PopOut,Icon::Fullscreen,Icon::ExitFullscreen];
        for icon in icons {
            let g=icon.glyph();
            let mut began=false;
            let mut segments=0;
            let check=|x:f32,y:f32| {assert!((1.0..=23.0).contains(&x)&&
                (1.0..=23.0).contains(&y),"{icon:?}: {x},{y}");};
            for &op in g.path {
                match op {
                    PathOp::Move(x,y)=>{check(x,y);began=true;}
                    PathOp::Line(x,y)=>{assert!(began);check(x,y);segments+=1;}
                    PathOp::Curve(x1,y1,x2,y2,x,y)=>{assert!(began);check(x1,y1);check(x2,y2);check(x,y);segments+=1;}
                    PathOp::Close=>{assert!(began);segments+=1;}
                }
            }
            assert!(segments>=2);
            assert!(g.stroke>=1.8 && g.stroke<=2.2);
            if g.fill {assert!(matches!(g.path.last(),Some(PathOp::Close)));}
        }
    }
}
