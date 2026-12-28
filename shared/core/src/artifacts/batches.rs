use synapse_protocol::project::{ProjectFile, BATCH_BYTES};

/// Splits the files in groups that fit in one answer. A larger file goes alone.
pub fn batches<'a>(files: &[&'a ProjectFile]) -> Vec<Vec<&'a ProjectFile>> {
    let mut batches: Vec<Vec<&ProjectFile>> = Vec::new();
    let mut size = 0;

    for file in files {
        match batches.last_mut() {
            Some(batch) if size + file.size <= BATCH_BYTES => batch.push(file),
            _ => {
                batches.push(vec![file]);
                size = 0;
            }
        }

        size += file.size;
    }

    batches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(size: u64) -> ProjectFile {
        ProjectFile {
            size,
            ..ProjectFile::default()
        }
    }

    #[test]
    fn a_batch_stays_small_and_a_large_file_goes_alone() {
        let files = [file(1), file(2), file(BATCH_BYTES * 2), file(3), file(BATCH_BYTES), file(1)];
        let sizes: Vec<Vec<u64>> =
            batches(&files.iter().collect::<Vec<_>>()).iter().map(|batch| batch.iter().map(|file| file.size).collect()).collect();

        assert_eq!(sizes, [vec![1, 2], vec![BATCH_BYTES * 2], vec![3], vec![BATCH_BYTES], vec![1]]);
    }
}
