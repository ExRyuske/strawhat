use memmap2::MmapMut;
use rustix::fs::{ftruncate, memfd_create, MemfdFlags};
use std::os::fd::AsFd;
use std::os::unix::io::OwnedFd;
use tiny_skia::Pixmap;
use wayland_client::protocol::{wl_buffer, wl_shm, wl_shm_pool};
use wayland_client::{Dispatch, QueueHandle};

pub struct ShmBuffer {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: wl_shm::Format,
    _fd: OwnedFd,
    mmap: MmapMut,
    pool: wl_shm_pool::WlShmPool,
    pub buffer: wl_buffer::WlBuffer,
}

impl ShmBuffer {
    pub fn create<D>(
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<D>,
        width: u32,
        height: u32,
        format: wl_shm::Format,
        buffer_udata: BufferSlot,
    ) -> Result<Self, String>
    where
        D: Dispatch<wl_shm_pool::WlShmPool, ()>
            + Dispatch<wl_buffer::WlBuffer, BufferSlot>
            + 'static,
    {
        let stride = width.checked_mul(4).ok_or("buffer stride overflow")?;
        let byte_len = (stride as usize)
            .checked_mul(height as usize)
            .ok_or("buffer size overflow")?;
        if byte_len == 0 {
            return Err("zero-sized shm buffer".to_string());
        }

        let fd = memfd_create(c"strawhat-shm", MemfdFlags::CLOEXEC)
            .map_err(|e| format!("memfd_create failed: {e}"))?;
        ftruncate(&fd, byte_len as u64).map_err(|e| format!("ftruncate failed: {e}"))?;
        let mmap =
            unsafe { MmapMut::map_mut(&fd).map_err(|e| format!("mmap shm buffer failed: {e}"))? };
        let pool = shm.create_pool(fd.as_fd(), byte_len as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            format,
            qh,
            buffer_udata,
        );
        Ok(Self {
            width,
            height,
            stride,
            format,
            _fd: fd,
            mmap,
            pool,
            buffer,
        })
    }

    pub fn data(&self) -> &[u8] {
        &self.mmap
    }

    pub fn write_pixmap_argb8888(&mut self, pixmap: &Pixmap) {
        let src = pixmap.data();
        let dst = &mut self.mmap[..];
        let copy_len = src.len().min(dst.len());
        // tiny-skia stores premultiplied RGBA; Wayland ARGB8888 (LE) is premultiplied BGRA.
        for (d, &s) in dst[..copy_len]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src[..copy_len].as_chunks::<4>().0.iter())
        {
            let px = u32::from_ne_bytes(s);
            let swapped =
                (px & 0xFF00_FF00) | ((px & 0x00FF_0000) >> 16) | ((px & 0x0000_00FF) << 16);
            *d = swapped.to_ne_bytes();
        }
    }
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
    }
}

#[derive(Debug, Clone, Copy)]
pub enum BufferSlot {
    Overlay(usize),
    SnapPreview(usize),
    Dock(usize),
    AiOverlay(usize),
    AiPrompt(usize),
    Capture,
}

pub struct DoubleBuffer {
    slots: [Option<ShmBuffer>; 2],
    in_use: [bool; 2],
}

impl DoubleBuffer {
    pub fn new() -> Self {
        Self {
            slots: [None, None],
            in_use: [false, false],
        }
    }

    pub fn release(&mut self, idx: usize) {
        if idx < 2 {
            self.in_use[idx] = false;
        }
    }

    pub fn clear(&mut self) {
        self.slots = [None, None];
        self.in_use = [false, false];
    }

    pub fn prewarm_slot0<D>(
        &mut self,
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<D>,
        width: u32,
        height: u32,
        slot: BufferSlot,
    ) where
        D: Dispatch<wl_shm_pool::WlShmPool, ()>
            + Dispatch<wl_buffer::WlBuffer, BufferSlot>
            + 'static,
    {
        let needs_alloc = match &self.slots[0] {
            Some(buf) => buf.width != width || buf.height != height,
            None => true,
        };
        if needs_alloc {
            if let Ok(mut buf) =
                ShmBuffer::create(shm, qh, width, height, wl_shm::Format::Argb8888, slot)
            {
                // Fault backing pages upfront so the first overlay open doesn't stall on mmap faults.
                buf.mmap.fill(0);
                self.slots[0] = Some(buf);
                self.in_use[0] = false;
            }
        }
    }

    pub fn acquire_with<D, F>(
        &mut self,
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<D>,
        width: u32,
        height: u32,
        make_slot: F,
    ) -> Result<(usize, &mut ShmBuffer), String>
    where
        D: Dispatch<wl_shm_pool::WlShmPool, ()>
            + Dispatch<wl_buffer::WlBuffer, BufferSlot>
            + 'static,
        F: FnOnce(usize) -> BufferSlot,
    {
        let idx = if !self.in_use[0] {
            0
        } else if !self.in_use[1] {
            1
        } else {
            // Fallback: reuse slot 0 if compositor hasn't sent Release yet.
            0
        };

        let needs_alloc = match &self.slots[idx] {
            Some(buf) => buf.width != width || buf.height != height,
            None => true,
        };
        if needs_alloc {
            self.slots[idx] = Some(ShmBuffer::create(
                shm,
                qh,
                width,
                height,
                wl_shm::Format::Argb8888,
                make_slot(idx),
            )?);
        }
        self.in_use[idx] = true;
        Ok((idx, self.slots[idx].as_mut().unwrap()))
    }
}
