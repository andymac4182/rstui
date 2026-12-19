    {
        use rstui_core::Color;
        use rstui_widgets::{Canvas,CanvasPixels,Marker,Painter,Shape};
        struct Layers { width:usize, height:usize }
        impl Shape for Layers {
            fn draw(&self,painter:&mut Painter) {
                // Two scalar calls per cell in raster order, including
                // 96,000 individual writes on the full-size surface.
                for y in 0..self.height {
                    for x in 0..self.width {
                        painter.paint_pixel(x,2*y,Color::Indexed(x as u8));
                        painter.paint_pixel(x,2*y+1,Color::Indexed(y as u8));
                    }
                }
            }
        }
        let image=Layers{width:usize::from(w),height:usize::from(h)};
        let mut pixels=CanvasPixels::with_capacity(image.width*image.height);
        paint!(Canvas::default().marker(Marker::HalfBlock).pixels(&mut pixels)
            .paint(|ctx|ctx.draw(&image)));
        paint!(Canvas::default().single_ink(Color::Blue).paint(|ctx|ctx.draw(&image)));
    }
