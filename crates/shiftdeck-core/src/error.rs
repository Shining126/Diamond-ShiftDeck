use std::path::PathBuf;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, ShiftDeckError>;

#[derive(Debug, Error)]
pub enum ShiftDeckError {
    #[error("File non trovato: {}", .0.display())]
    FileNotFound(PathBuf),

    #[error("Il file di destinazione esiste già e la sovrascrittura non è abilitata: {}", .0.display())]
    DestinationExists(PathBuf),

    #[error("Errore I/O su {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("Impossibile sostituire il file {} (bloccato da un altro processo): {source}", path.display())]
    FileLocked {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("Motore PDFium non disponibile: {0}")]
    PdfiumUnavailable(String),

    #[error("Errore PDF: {0}")]
    Pdf(String),

    #[error("Errore elaborazione immagine: {0}")]
    Image(String),

    #[error("FFmpeg non trovato o non eseguibile: {0}")]
    FfmpegUnavailable(String),

    #[error("Errore conversione video: {0}")]
    Video(String),

    #[error("Argomento non valido: {0}")]
    InvalidArgument(String),

    #[error("Operazione annullata dall'utente")]
    Cancelled,

    #[error("Errore IPC istanza singola: {0}")]
    Ipc(String),
}
