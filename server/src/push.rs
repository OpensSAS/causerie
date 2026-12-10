//! Notifications push vers les applications mobiles (APNs pour iOS, FCM pour Android).
//!
//! L'envoi réel vers Apple et Google est ajouté à l'étape « Android et notifications push » ;
//! pour l'instant, cette fonction ne fait rien.

use serde_json::Value;

use crate::state::AppState;

/// Prévient par push les destinataires d'un nouveau message (messages directs et mentions).
pub fn notify_message(_state: AppState, _message: Value, _mentioned: Vec<i64>) {}
