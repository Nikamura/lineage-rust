use super::GroundGrid;
use glam::{Vec2, Vec3};
use killer_platform::slices;
use std::io::{self, Read, Write};

const MAGIC: &[u8; 8] = b"KLRGND01";

fn invalid() -> io::Error { io::Error::new(io::ErrorKind::InvalidData, "the prepared ground is damaged") }

fn write_u32(out: &mut impl Write, value: u32) -> io::Result<()> { out.write_all(&value.to_le_bytes()) }

fn write_list(out: &mut impl Write, list: &[u32]) -> io::Result<()> {
    write_u32(out, u32::try_from(list.len()).map_err(|_| invalid())?)?;
    list.iter().try_for_each(|&value| write_u32(out, value))
}

fn read_u32(input: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

/// Reads `count` parts of `WORDS` words, with a look at the time in between. The list grows as it is read, so that a damaged
/// count can't ask for all the memory there is.
async fn read_parts<const WORDS: usize, T>(input: &mut impl Read, count: u32, part: impl Fn([u32; WORDS]) -> T) -> io::Result<Vec<T>> {
    const STEP: usize = 1024;
    let mut left = count as usize;
    let mut list = Vec::with_capacity(left.min(1 << 20));
    let mut bytes = vec![0; STEP.min(left) * WORDS * 4];
    while left > 0 {
        slices::breathe().await;
        let now = STEP.min(left);
        let bytes = &mut bytes[..now * WORDS * 4];
        input.read_exact(bytes)?;
        list.extend(bytes.as_chunks::<4>().0.as_chunks::<WORDS>().0.iter().map(|words| part(words.map(u32::from_le_bytes))));
        left -= now;
    }
    Ok(list)
}

async fn read_list(input: &mut impl Read, limit: u32) -> io::Result<Vec<u32>> {
    let count = read_u32(input)?;
    let list = read_parts(input, count, |[value]| value).await?;
    if list.iter().any(|&value| value > limit) { return Err(invalid()); }
    Ok(list)
}

impl GroundGrid {
    pub fn write_cache(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(MAGIC)?;
        self.write(out)
    }

    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        for value in self.origin.to_array() { out.write_all(&value.to_le_bytes())?; }
        for value in [self.columns, self.rows, self.triangles.len()] { write_u32(out, u32::try_from(value).map_err(|_| invalid())?)?; }
        for value in self.triangles.iter().flatten().flat_map(|point| point.to_array()) { out.write_all(&value.to_le_bytes())?; }
        for list in [&self.cell_start, &self.cell_triangles, &self.large_triangles] { write_list(out, list)?; }
        out.write_all(&[u8::from(self.seam.is_some())])?;
        self.seam.as_ref().map_or(Ok(()), |seam| seam.write(out))
    }

    #[cfg(test)]
    pub fn read_cache(input: &mut impl Read) -> io::Result<Self> {
        slices::finish(Self::read_in_slices(input))
    }

    pub async fn read_in_slices(input: &mut impl Read) -> io::Result<Self> {
        let mut magic = [0; 8];
        input.read_exact(&mut magic)?;
        if &magic != MAGIC { return Err(invalid()); }
        let mut grid = Self::read(input).await?;
        let mut seam = [0];
        input.read_exact(&mut seam)?;
        if seam[0] != 0 {
            grid.seam = Some(Box::new(Self::read(input).await?));
            input.read_exact(&mut seam)?;
            // A seam has none of its own.
            if seam[0] != 0 { return Err(invalid()); }
        }
        Ok(grid)
    }

    async fn read(input: &mut impl Read) -> io::Result<Self> {
        let origin = Vec2::new(f32::from_bits(read_u32(input)?), f32::from_bits(read_u32(input)?));
        let (columns, rows, count) = (read_u32(input)? as usize, read_u32(input)? as usize, read_u32(input)?);
        let triangles: Vec<[Vec3; 3]> = read_parts(input, count, |words: [u32; 9]| {
            let p = words.map(f32::from_bits);
            [Vec3::new(p[0], p[1], p[2]), Vec3::new(p[3], p[4], p[5]), Vec3::new(p[6], p[7], p[8])]
        }).await?;
        let cell_start = read_list(input, u32::MAX).await?;
        let cell_triangles = read_list(input, count.saturating_sub(1)).await?;
        let large_triangles = read_list(input, count.saturating_sub(1)).await?;
        let cells = columns.checked_mul(rows).ok_or_else(invalid)?;
        let fits = if cells == 0 { cell_start.is_empty() && cell_triangles.is_empty() } else {
            cell_start.len() == cells + 1 && cell_start.is_sorted() && cell_start.last().is_some_and(|&end| end as usize == cell_triangles.len())
        };
        let filled = count > 0 || (cell_triangles.is_empty() && large_triangles.is_empty());
        if !fits || !filled { return Err(invalid()); }
        Ok(Self { origin, columns, rows, cell_start, cell_triangles, large_triangles, triangles, seam: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ground_comes_back_as_it_was_and_damage_is_noticed() {
        let slope = |x: f32| [Vec3::new(x, 0.0, 5.0), Vec3::new(x + 90.0, 0.0, 9.0), Vec3::new(x, 90.0, 7.0)];
        let mut grid = GroundGrid::from_triangles((0..40).map(|n| slope(n as f32 * 50.0)).chain([slope(0.0).map(|p| p * Vec3::new(9_000.0, 9_000.0, 1.0))]).collect());
        assert_eq!(grid.large_triangles.len(), 1);
        for seam in [None, Some(Box::new(GroundGrid::from_triangles(vec![slope(2_100.0)])))] {
            grid.seam = seam;
            let mut bytes = Vec::new();
            grid.write_cache(&mut bytes).unwrap();
            let mut input = bytes.as_slice();
            let back = GroundGrid::read_cache(&mut input).unwrap();
            assert!(input.is_empty());
            assert_eq!(format!("{back:?}"), format!("{grid:?}"));
            assert_eq!(back.ground_at(20.0, 20.0, 100.0, -100.0), grid.ground_at(20.0, 20.0, 100.0, -100.0));
            assert!(GroundGrid::read_cache(&mut &bytes[..bytes.len() - 1]).is_err());
            bytes[0] ^= 1;
            assert!(GroundGrid::read_cache(&mut bytes.as_slice()).is_err());
        }
        let mut empty = Vec::new();
        GroundGrid::default().write_cache(&mut empty).unwrap();
        assert_eq!(GroundGrid::read_cache(&mut empty.as_slice()).unwrap().triangle_count(), 0);
    }
}
