//! Узел слоя исполнения (раздел 3.6.4): именованная единица с метками и отметкой
//! активности. Узел считается протухшим, если давно не присылал heartbeat.

use crate::ids::NodeId;
use std::time::{Duration, SystemTime};

/// Узел слоя исполнения.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub labels: Vec<String>,
    pub last_heartbeat: SystemTime,
}

impl Node {
    /// Протух ли узел: с последнего heartbeat прошло больше `ttl`.
    pub fn is_stale(&self, now: SystemTime, ttl: Duration) -> bool {
        match now.duration_since(self.last_heartbeat) {
            Ok(elapsed) => elapsed > ttl,
            Err(_) => false, // heartbeat в будущем — считаем активным
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(last: SystemTime) -> Node {
        Node {
            id: NodeId::new(1),
            name: "n1".into(),
            labels: vec!["cpu".into()],
            last_heartbeat: last,
        }
    }

    #[test]
    fn fresh_node_is_not_stale() {
        let now = SystemTime::now();
        let n = node(now);
        assert!(!n.is_stale(now + Duration::from_secs(5), Duration::from_secs(30)));
    }

    #[test]
    fn old_node_is_stale() {
        let now = SystemTime::now();
        let n = node(now);
        assert!(n.is_stale(now + Duration::from_secs(60), Duration::from_secs(30)));
    }
}
