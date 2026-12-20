//! Draws a map to a PNG without a window:
//!
//!     cargo run --example snapshot -- out.png pencil -73.5674 45.5019 14 [pitch] [bearing] [--globe] [--landmarks]

use cartouche::styles::{Classic, Pencil, Topo};
use cartouche::{Camera, Map, Options, Shape, Source, Style};
use std::sync::Arc;
use std::time::Duration;

const SIZE: [u32; 2] = [1400, 900];
const DENSITY: f64 = 2.0;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |index: usize, default: f64| {
        args.get(index)
            .and_then(|a| a.parse().ok())
            .unwrap_or(default)
    };
    let out = args.first().map_or("map.png", String::as_str);
    let style: Arc<dyn Style> = match args.get(1).map(String::as_str) {
        Some("night") => Arc::new(Classic::night()),
        Some("pencil") => Arc::new(Pencil::default()),
        Some("topo") => Arc::new(Topo::default()),
        _ => Arc::new(Classic::day()),
    };

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
        .expect("a graphics adapter");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default())).expect("a graphics device");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut map = Map::new(
        device.clone(),
        queue.clone(),
        format,
        Options {
            source: Source::openfreemap(),
            style,
            center: [number(2, -73.5674), number(3, 45.5019)],
            zoom: number(4, 13.0),
            globe: args.iter().any(|arg| arg == "--globe"),
            font: None,
            wake: Arc::new(|| {}),
        },
    )
    .expect("the built-in font");
    if args.iter().any(|arg| arg == "--landmarks") {
        let places = vec![
            Shape::point(-73.5772, 45.5048, "McGill"),
            Shape::point(-73.5540, 45.5088, "Old Port"),
        ];
        map.set_layer("landmarks", places);
    }
    map.resize(SIZE[0], SIZE[1], DENSITY);
    map.set_camera(Camera {
        pitch: number(5, 0.0).to_radians(),
        bearing: number(6, 0.0).to_radians(),
        ..*map.camera()
    });

    // Give the tiles time to arrive and the labels time to fade in.
    for _ in 0..150 {
        map.update();
        std::thread::sleep(Duration::from_millis(30));
    }

    let size = wgpu::Extent3d {
        width: SIZE[0],
        height: SIZE[1],
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    map.render(&texture.create_view(&Default::default()));

    let row = (SIZE[0] * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * SIZE[1]),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |result| {
        result.expect("the picture to read back")
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("the GPU to finish");
    let data = buffer.slice(..).get_mapped_range().expect("the picture");
    let pixels: Vec<u8> = data
        .chunks(row as usize)
        .flat_map(|line| &line[..(SIZE[0] * 4) as usize])
        .copied()
        .collect();

    let file = std::io::BufWriter::new(std::fs::File::create(out).expect("a file to write"));
    let mut encoder = png::Encoder::new(file, SIZE[0], SIZE[1]);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().expect("a PNG header");
    writer.write_image_data(&pixels).expect("PNG data");
}
